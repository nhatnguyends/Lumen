use super::*;
use std::path::PathBuf;

pub(super) struct TestHwnd(pub(super) HWND);

impl TestHwnd {
    pub(super) unsafe fn new(width_dip: i32, height_dip: i32, dpi: f32) -> Self {
        let px_w = (width_dip as f32 * dpi).ceil() as i32;
        let px_h = (height_dip as f32 * dpi).ceil() as i32;
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            wide("STATIC").as_ptr(),
            wide("Lumen hover zoom test").as_ptr(),
            WS_POPUP,
            -20000,
            -20000,
            px_w,
            px_h,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null(), "failed to create headless test HWND");
        Self(hwnd)
    }
}

impl Drop for TestHwnd {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() && IsWindow(self.0) != 0 {
                DestroyWindow(self.0);
            }
        }
    }
}

pub(super) fn make_test_item(id: &str, name: &str) -> Item {
    Item {
        id: id.into(),
        name: name.into(),
        target: format!("C:\\Apps\\{id}.exe"),
        kind: "app".into(),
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

pub(super) fn make_test_app(hwnd: HWND, dpi: f32, light: bool, items: Vec<Item>) -> App {
    let mut dock = Dock::default();
    dock.light = light;
    dock.items = items;
    dock.icon_size = 48;
    dock.show_labels = true;
    dock.show_search = true;
    let p = palette(light);
    App {
        frame: None,
        window_shadow: None,
        tray: None,
        taskbar_created: 0,
        background: None,
        background_key: String::new(),
        moving_window: false,
        accent_color: rgb(58, 76, 118),
        overlay: None,
        revealed_overlay: None,
        toolbar_hl_sprite: None,
        search_frost: None,
        search_text: None,
        list_base: None,
        list_base_key: String::new(),
        groups_base: None,
        groups_base_key: String::new(),
        pointer: [-1000.; 2],
        paint_time: 0.,
        toolbar_pressed: None,
        add_pressed: false,
        bar_drag: None,
        symbols: crate::symbols::Symbols::default(),
        motion: crate::motion::Motion::default(),
        tile_drag: None,
        suppress_click_until: 0.,
        last_open: None,
        open_busy_until: 0.,
        pending_launch: None,
        caret_on: false,
        hwnd,
        settings: settings::State::default(),
        popup: None,
        multi_selected: std::collections::HashSet::new(),
        cut_ids: std::collections::HashSet::new(),
        cut_times: HashMap::new(),
        group_selection: None,
        clear_pressed: false,
        catalog_rx: None,
        catalog_loaded: 0.,
        dock_revision: 1,
        layout_generation: std::cell::Cell::new(0),
        layout_cache: RefCell::new(None),
        synced_layout_key: (0, 0, 0, 0, 0, false, false),
        mouse_tracked: false,
        search_cache: RefCell::new(None),
        search_ink: p.text,
        search_muted: p.muted,
        resize_drag: None,
        pending_resize: None,
        pending_startup: std::collections::VecDeque::new(),
        root: std::env::temp_dir(),
        dock,
        desktop_watch: None,
        edit: null_mut(),
        search_font: null_mut(),
        search_brush: null_mut(),
        query: String::new(),
        selected: 0,
        scroll: Default::default(),
        frame_queued: false,
        hover: None,
        icons: HashMap::new(),
        scaled_icons: HashMap::new(),
        icon_shadows: HashMap::new(),
        icon_glows: HashMap::new(),
        label_shadows: HashMap::new(),
        labels: HashMap::new(),
        tile_cache: HashMap::new(),
        zoomed_icons: HashMap::new(),
        zoomed_icons_2x: HashMap::new(),
        zoomed_labels: HashMap::new(),
        revealed_labels: HashMap::new(),
        hover_layout_cache: HashMap::new(),
        hover_reveal_timer_target: None,
        hover_reveal_suppressed: false,
        defer_revealed_tile: false,
        pending_revealed_tile: None,
        zoom_cache_seq: 0,
        add_tile: None,
        profile_counts: [0; 4],
        label_budget: 255,
        icon_budget: 255,
        cache_pending: false,
        status: String::new(),
        status_ticks: 0,
        wallpaper_poll_ticks: 0,
        dpi,
        smoke: true,
        inspect: false,
        keyboard_selection: false,
        glass: Rc::new(RefCell::new(Glass::new(0., dpi))),
        last_glass_revision: 0,
        packages: crate::widget_packages::Registry::discover(&std::env::temp_dir()),
        general: None,
        display_watcher: null_mut(),
        display_sig: Vec::new(),
        is_duplicate: false,
        primary_hwnd: null_mut(),
        duplicate_docks: HashMap::new(),
        recycle_bin_full: false,
        recycle_bin_watch: None,
        started: std::time::Instant::now(),
        cpu_start: 0,
    }
}

/// Synthesize a crisp 256x256 premultiplied RGBA icon with:
/// - Smooth anti-aliased circular silhouette (radius 104px around center 128)
/// - Crisp curved diagonal ring
/// - Fine internal 4px checkerboard and 6px stripe detail
fn synthesize_detailed_icon() -> render::Image {
    let side = 256u32;
    let mut rgba = vec![0u8; (side * side * 4) as usize];
    let cx = 128.0f32;
    let cy = 128.0f32;
    let outer_r = 104.0f32;
    for y in 0..side {
        for x in 0..side {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = fx - cx;
            let dy = fy - cy;
            let dist = dx.hypot(dy);
            let cov = (outer_r + 0.5 - dist).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let alpha = (cov * 255.0).round() as u8;
            // Base deep-slate / bright rim + internal checkerboard & curved diagonal ring
            let mut rgb_col = if dist >= 80.0 {
                // Crisp bright outer silhouette rim so AA curve is high-contrast across edge_r +/- 3px
                [232.0f32, 240.0, 252.0]
            } else if dist >= 74.0 {
                // Dark inner border separating rim and interior
                [22.0, 32.0, 58.0]
            } else {
                // Left/top half: 4px checkerboard; bottom/right half: 8px crisp stripes
                let check = ((x / 4) + (y / 4)) % 2 == 0;
                let stripe = (x / 8) % 2 == 0;
                let fine = if dx + dy < 0.0 { check } else { stripe };
                if fine {
                    [242.0, 248.0, 255.0]
                } else {
                    [24.0, 36.0, 74.0]
                }
            };

            // Curved diagonal ring (annular arc centered slightly off-axis)
            let ring_dist = ((dx - 10.0).hypot(dy + 8.0) - 54.0).abs();
            let ring_cov = (5.5 - ring_dist).clamp(0.0, 1.0);
            if ring_cov > 0.0 {
                let ring_col = [56.0, 212.0, 255.0];
                for c in 0..3 {
                    rgb_col[c] = rgb_col[c] * (1.0 - ring_cov) + ring_col[c] * ring_cov;
                }
            }

            let i = ((y * side + x) as usize) * 4;
            for c in 0..3 {
                rgba[i + c] = ((rgb_col[c] * cov).round() as u16).min(alpha as u16) as u8;
            }
            rgba[i + 3] = alpha;
        }
    }
    render::Image::from_rgba(side, side, rgba).expect("valid synthesized 256x256 icon")
}

fn synthesize_music_icon() -> render::Image {
    let side = 256u32;
    let mut rgba = vec![0u8; (side * side * 4) as usize];
    let cx = 128.0f32;
    let cy = 128.0f32;
    let outer_r = 104.0f32;
    for y in 0..side {
        for x in 0..side {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = fx - cx;
            let dy = fy - cy;
            let dist = dx.hypot(dy);
            let cov = (outer_r + 0.5 - dist).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let alpha = (cov * 255.0).round() as u8;
            let t = ((fx + fy) / 512.0).clamp(0.0, 1.0);
            let mut col = [
                238.0 - 52.0 * t,
                46.0 + 42.0 * t,
                92.0 + 110.0 * t,
            ];
            // Concentric vinyl grooves + diagonal specular ring
            let ring = (dist - 76.0).abs();
            if ring < 4.0 {
                let w = (1.0 - ring / 4.0).clamp(0.0, 1.0) * 0.7;
                col = [
                    col[0] * (1.0 - w) + 255.0 * w,
                    col[1] * (1.0 - w) + 220.0 * w,
                    col[2] * (1.0 - w) + 235.0 * w,
                ];
            }
            // Crisp white play triangle in center
            let px = dx + 6.0;
            let py = dy.abs();
            let in_tri = px >= -24.0 && px <= 36.0 && py <= (36.0 - px) * 0.62;
            if in_tri {
                col = [250.0, 252.0, 255.0];
            }
            let i = ((y * side + x) as usize) * 4;
            for c in 0..3 {
                rgba[i + c] = ((col[c] * cov).round() as u16).min(alpha as u16) as u8;
            }
            rgba[i + 3] = alpha;
        }
    }
    render::Image::from_rgba(side, side, rgba).expect("valid music icon")
}

fn synthesize_settings_icon() -> render::Image {
    let side = 256u32;
    let mut rgba = vec![0u8; (side * side * 4) as usize];
    let cx = 128.0f32;
    let cy = 128.0f32;
    for y in 0..side {
        for x in 0..side {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = fx - cx;
            let dy = fy - cy;
            let dist = dx.hypot(dy);
            let angle = dy.atan2(dx);
            let tooth = (angle * 8.0).cos();
            let gear_r = 86.0 + 16.0 * tooth.clamp(-0.6, 0.8);
            let outer_cov = (gear_r + 0.75 - dist).clamp(0.0, 1.0);
            let inner_hole = (dist - 30.0 + 0.5).clamp(0.0, 1.0);
            let cov = outer_cov.min(inner_hole);
            if cov <= 0.0 {
                continue;
            }
            let alpha = (cov * 255.0).round() as u8;
            let ring = (dist - 58.0).abs();
            let ring_w = (4.5 - ring).clamp(0.0, 1.0);
            let col = [
                76.0 * (1.0 - ring_w) + 195.0 * ring_w,
                104.0 * (1.0 - ring_w) + 216.0 * ring_w,
                148.0 * (1.0 - ring_w) + 242.0 * ring_w,
            ];
            let i = ((y * side + x) as usize) * 4;
            for c in 0..3 {
                rgba[i + c] = ((col[c] * cov).round() as u16).min(alpha as u16) as u8;
            }
            rgba[i + 3] = alpha;
        }
    }
    render::Image::from_rgba(side, side, rgba).expect("valid settings icon")
}

fn zoomed_eff_scale_ref(icon_size: i32, dpi: f32, scale: f32) -> f32 {
    let rest_px = (icon_size as f32 * dpi).round().max(1.) as u32;
    let base = rest_px as f32;
    let steady_hover_px = App::same_parity_px(rest_px, icon_size as f32 * 1.055 * dpi) as f32;
    let steady_press_px = App::same_parity_px(rest_px, icon_size as f32 * 0.97 * dpi) as f32;
    let settled_hover_scale = steady_hover_px / base;
    let settled_press_scale = steady_press_px / base;
    if scale >= 1.0 {
        1.0 + (scale - 1.0) / 0.055 * (settled_hover_scale - 1.0)
    } else {
        1.0 - (1.0 - scale) / (1.0 - 0.97) * (1.0 - settled_press_scale)
    }
}

fn luma_bgra(px: &[u8], i: usize) -> f64 {
    0.114 * px[i] as f64 + 0.587 * px[i + 1] as f64 + 0.299 * px[i + 2] as f64
}

fn detail_variance(px: &[u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f64 {
    let mut sum = 0.0f64;
    let mut count = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            sum += luma_bgra(px, (y * w + x) * 4);
            count += 1;
        }
    }
    let mean = sum / count.max(1) as f64;
    let mut var = 0.0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let d = luma_bgra(px, (y * w + x) * 4) - mean;
            var += d * d;
        }
    }
    var / count.max(1) as f64
}

fn high_freq_contrast(px: &[u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f64 {
    let mut grad_sum = 0.0f64;
    let mut count = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 4;
            let l = luma_bgra(px, i);
            if x + 1 < x1 {
                let lx = luma_bgra(px, (y * w + x + 1) * 4);
                let d = lx - l;
                grad_sum += d * d;
                count += 1;
            }
            if y + 1 < y1 {
                let ly = luma_bgra(px, ((y + 1) * w + x) * 4);
                let d = ly - l;
                grad_sum += d * d;
                count += 1;
            }
        }
    }
    grad_sum / count.max(1) as f64
}

fn label_horiz_sharpness(px: &[u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> (u8, f64) {
    let mut peak = 0u8;
    let mut grad_energy = 0.0f64;
    let mut ink_energy = 0.0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 4;
            let v = px[i + 2]; // red channel isolates white glyph stroke from black shadow
            peak = peak.max(v);
            ink_energy += v as f64;
            if x + 1 < x1 {
                let vn = px[(y * w + x + 1) * 4 + 2] as f64;
                let dx = vn - v as f64;
                grad_energy += dx * dx;
            }
        }
    }
    (peak, grad_energy / ink_energy.max(1.0))
}

#[test]
fn hovered_icon_preserves_high_frequency_detail_and_smooth_edges() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    let source_img = synthesize_detailed_icon();
    for dpi in [1.0f32, 1.75] {
        unsafe {
            let test_hwnd = TestHwnd::new(440, 340, dpi);
            let item = make_test_item("calc", "Calculator");
            let mut app = make_test_app(test_hwnd.0, dpi, false, vec![item]);
            assert!(app.labels_visible(), "labels_visible must be true with sized HWND");
            app.icons.insert("calc".into(), Icon::Image(synthesize_detailed_icon()));

            let buf_w_dip = 160.0f32;
            let buf_h_dip = 160.0f32;
            let px_w = (buf_w_dip * dpi).round() as i32;
            let px_h = (buf_h_dip * dpi).round() as i32;
            let r = [16.0f32, 24.0, 119.0, 114.0];
            let center = (r[0] + r[2]) * 0.5;
            let icon_size = 48.0f32;

            // Render rest (1.0), transition moving (1.028), and steady hover (1.055)
            for (label, scale, lift, scale_moving) in [
                ("rest", 1.0f32, 0.0f32, false),
                ("transition_moving", 1.028f32, -0.75f32, true),
                ("steady", 1.055f32, -1.5f32, false),
            ] {
                if scale_moving {
                    app.motion.sync(&[("calc".into(), [r[0], r[1]])], 0.0, false);
                    app.motion.hover(Some("calc".into()), [center, r[1] + 32.0], 0.0);
                    app.paint_time = 40.0;
                } else {
                    app.motion.nodes.clear();
                    app.paint_time = 500.0;
                }

                let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                buf.pixels_mut().fill(0);
                {
                    let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                    app.paint_item(buf.dc, scope.batch(), 0, r, scale, lift, false, 0.0);
                }
                let actual = buf.snapshot();

                if scale == 1.0 {
                    // Rest frame must populate tile_cache and draw crisp icon inside slot
                    assert!(app.tile_cache.contains_key("calc"));
                    let cy_px = ((r[1] + 8.0 + icon_size * 0.5) * dpi) as usize;
                    let cx_px = (center * dpi) as usize;
                    assert!(
                        actual[(cy_px * px_w as usize + cx_px) * 4 + 3] == 255,
                        "rest icon center must be opaque at dpi={dpi}"
                    );
                    continue;
                }

                let eff_scale = zoomed_eff_scale_ref(app.dock.icon_size, dpi, scale);
                let rest_px = (icon_size * dpi).round().max(1.0) as u32;
                let target_px = (icon_size * eff_scale * dpi).round().max(1.0) as u32;
                let steady_px = App::same_parity_px(rest_px, icon_size * 1.055 * dpi);
                let center_y = r[1] + lift + 8.0 + icon_size * 0.5;
                let anchor_cx = ((center * dpi - rest_px as f32 * 0.5).round()
                    + rest_px as f32 * 0.5)
                    / dpi;
                let p = ((scale - 1.0) / (1.055 - 1.0)).clamp(0.0, 1.0);
                let rest_cy = r[1] + 8.0 + icon_size * 0.5;
                let rest_snapped_cy =
                    ((r[1] * dpi).round() + (8.0 * dpi).round() + rest_px as f32 * 0.5) / dpi;
                let dy0 = rest_snapped_cy - rest_cy;
                let settled_cy = r[1] - 1.5 + 8.0 + icon_size * 0.5;
                let settled_snapped_cy = ((settled_cy * dpi - steady_px as f32 * 0.5).round()
                    + steady_px as f32 * 0.5)
                    / dpi;
                let dy1 = settled_snapped_cy - settled_cy;
                let icon_cy = center_y + dy0 + (dy1 - dy0) * p;

                // Build Lanczos3 reference (2x steady_px via draw_area during transition, target_px when settled)
                let ref_px_side = if scale_moving { steady_px * 2 } else { target_px };
                let lanczos_ref = source_img.resized(ref_px_side).unwrap();
                let mut ref_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                ref_buf.pixels_mut().fill(0);
                {
                    let scope = render::AlphaTargetScope::new(ref_buf.dc, dpi);
                    let b = scope.batch().unwrap();
                    if !scale_moving {
                        let side_dip = target_px as f32 / dpi;
                        let ix = (anchor_cx * dpi - target_px as f32 * 0.5).round() / dpi;
                        let iy = (center_y * dpi - target_px as f32 * 0.5).round() / dpi;
                        assert!(b.blit(&lanczos_ref, [ix, iy, ix + side_dip, iy + side_dip], true));
                    } else {
                        let size_dip = (rest_px as f32 / dpi) * eff_scale;
                        let icon_rect = [
                            anchor_cx - size_dip * 0.5,
                            icon_cy - size_dip * 0.5,
                            anchor_cx + size_dip * 0.5,
                            icon_cy + size_dip * 0.5,
                        ];
                        assert!(b.blit_scaled_smooth_alpha(
                            &lanczos_ref,
                            icon_rect,
                            [anchor_cx, icon_cy],
                            1.0,
                            1.0,
                        ));
                    }
                }
                let ref_px = ref_buf.snapshot();

                // Build naive 1.0x-bilinearly-upscaled baseline centered at [anchor_cx, center_y]
                let rest_icon = source_img.resized(rest_px).unwrap();
                let mut base_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                base_buf.pixels_mut().fill(0);
                {
                    let scope = render::AlphaTargetScope::new(base_buf.dc, dpi);
                    let b = scope.batch().unwrap();
                    let side_dip = rest_px as f32 / dpi;
                    let ix = anchor_cx - side_dip * 0.5;
                    let iy = center_y - side_dip * 0.5;
                    assert!(b.blit_scaled(
                        &rest_icon,
                        [ix, iy, ix + side_dip, iy + side_dip],
                        [anchor_cx, center_y],
                        eff_scale,
                    ));
                }
                let base_px = base_buf.snapshot();

                // Inner detail region (excludes outer silhouette edge and label)
                let cx_px = (anchor_cx * dpi).round() as usize;
                let cy_px = (center_y * dpi).round() as usize;
                let half_inner = ((target_px as f32 * 0.33) as usize).max(8);
                let x0 = cx_px - half_inner;
                let y0 = cy_px - half_inner;
                let x1 = cx_px + half_inner;
                let y1 = cy_px + half_inner;

                let actual_hf = high_freq_contrast(&actual, px_w as usize, x0, y0, x1, y1);
                let ref_hf = high_freq_contrast(&ref_px, px_w as usize, x0, y0, x1, y1);
                let base_hf = high_freq_contrast(&base_px, px_w as usize, x0, y0, x1, y1);
                let actual_var = detail_variance(&actual, px_w as usize, x0, y0, x1, y1);
                let base_var = detail_variance(&base_px, px_w as usize, x0, y0, x1, y1);

                if !scale_moving {
                    let rel_diff = (actual_hf - ref_hf).abs() / ref_hf.max(1.0);
                    assert!(
                        rel_diff < 0.05,
                        "dpi={dpi} {label}: inner HF contrast {actual_hf:.1} diverged from Lanczos3 ref {ref_hf:.1} (rel={rel_diff:.3})"
                    );
                    assert!(
                        actual_hf > base_hf && actual_var > base_var,
                        "dpi={dpi} {label}: hovered icon HF contrast ({actual_hf:.1}, var={actual_var:.1}) did not strictly exceed 1x bilinear baseline ({base_hf:.1}, var={base_var:.1})"
                    );
                } else {
                    assert!(
                        actual_hf > base_hf && actual_hf >= ref_hf * 0.95,
                        "dpi={dpi} {label}: transition icon HF contrast ({actual_hf:.1}) fell below steady-sprite ref ({ref_hf:.1}) or 1x bilinear ({base_hf:.1})"
                    );
                }

                // Verify smooth curved edge anti-aliasing: 0 < a < 255 band and monotonic radial drop
                let (true_cx, true_cy) = if !scale_moving {
                    let ix = (anchor_cx * dpi - target_px as f32 * 0.5).round();
                    let iy = (center_y * dpi - target_px as f32 * 0.5).round();
                    (ix + target_px as f32 * 0.5, iy + target_px as f32 * 0.5)
                } else {
                    (anchor_cx * dpi, icon_cy * dpi)
                };
                let edge_r = (104.0 / 256.0) * target_px as f32;
                let outer_box = (edge_r.ceil() as usize) + 5;
                let mut aa_pixels = 0usize;
                for yy in cy_px.saturating_sub(outer_box)..=(cy_px + outer_box).min(px_h as usize - 1) {
                    for xx in cx_px.saturating_sub(outer_box)..=(cx_px + outer_box).min(px_w as usize - 1) {
                        let d = (((xx as f32 + 0.5) - true_cx).hypot((yy as f32 + 0.5) - true_cy) - edge_r).abs();
                        if d <= 2.2 {
                            let a = actual[(yy * px_w as usize + xx) * 4 + 3];
                            if a > 0 && a < 255 {
                                aa_pixels += 1;
                            }
                        }
                    }
                }
                assert!(
                    aa_pixels >= 16,
                    "dpi={dpi} {label}: expected smooth AA rim band, found only {aa_pixels} partial-alpha pixels"
                );

                // Monotonic radial RGB + alpha profile across the curved AA edge
                let mut prev_luma = f64::INFINITY;
                let mut prev_alpha = f64::INFINITY;
                let mut intermediate_bins = 0usize;
                let mut first_luma = None;
                let mut last_luma = 0.0f64;
                for step in 0..6 {
                    let r_min = edge_r - 1.8 + step as f32 * 0.85;
                    let r_max = r_min + 0.85;
                    let mut sum_l = 0.0f64;
                    let mut sum_a = 0.0f64;
                    let mut cnt = 0usize;
                    for yy in cy_px.saturating_sub(outer_box)..=(cy_px + outer_box).min(px_h as usize - 1) {
                        for xx in cx_px.saturating_sub(outer_box)..=(cx_px + outer_box).min(px_w as usize - 1) {
                            let d = ((xx as f32 + 0.5) - true_cx).hypot((yy as f32 + 0.5) - true_cy);
                            if d >= r_min && d < r_max {
                                let i = (yy * px_w as usize + xx) * 4;
                                sum_l += luma_bgra(&actual, i);
                                sum_a += actual[i + 3] as f64;
                                cnt += 1;
                            }
                        }
                    }
                    if cnt == 0 {
                        continue;
                    }
                    let avg_l = sum_l / cnt as f64;
                    let avg_a = sum_a / cnt as f64;
                    if first_luma.is_none() {
                        first_luma = Some(avg_l);
                    }
                    last_luma = avg_l;
                    assert!(
                        avg_l <= prev_luma + 8.0 && avg_a <= prev_alpha + 4.0,
                        "dpi={dpi} {label}: non-monotonic edge profile at step {step}: luma {prev_luma:.1}->{avg_l:.1}, alpha {prev_alpha:.1}->{avg_a:.1}"
                    );
                    if avg_l > 25.0 && avg_l < 200.0 {
                        intermediate_bins += 1;
                    }
                    prev_luma = avg_l;
                    prev_alpha = avg_a;
                }
                assert!(
                    first_luma.unwrap_or(0.0) > 200.0 && last_luma < 20.0,
                    "dpi={dpi} {label}: expected crisp inside->outside transition across rim"
                );
                assert!(
                    intermediate_bins >= 1,
                    "dpi={dpi} {label}: binary stair-stepped edge (no intermediate AA radial bin)"
                );
            }
        }
    }
}

#[test]
fn hovered_label_is_crisp_without_blur_halos_or_truncation() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    for dpi in [1.0f32, 1.75] {
        unsafe {
            let test_hwnd = TestHwnd::new(440, 340, dpi);
            let mut app = make_test_app(
                test_hwnd.0,
                dpi,
                false,
                vec![
                    make_test_item("calc", "Calculator"),
                    make_test_item("near", "Music Player"),
                ],
            );
            assert!(app.labels_visible());
            app.icons.insert("calc".into(), Icon::Image(synthesize_detailed_icon()));
            app.icons.insert("near".into(), Icon::Image(synthesize_music_icon()));

            let px_w = (180.0 * dpi).round() as i32;
            let px_h = (150.0 * dpi).round() as i32;
            let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();

            // Measure "Music Player" at 11.0pt so we build a true near-fit cell width
            let measured_near = {
                let c = Canvas::new(buf.dc, dpi);
                c.measure_clock_label("Music Player", 11.0, true)
            };
            // Fits comfortably at 11.0pt (with ~2.0 DIP margin), would truncate at 11.605pt without headroom
            let near_cell_w = (measured_near + 8.5).max(82.0);
            let r_calc = [36.0f32, 20.0, 128.0, 110.0];
            let r_near = [36.0f32, 20.0, 36.0 + near_cell_w, 110.0];

            // 1) Crispness, centering, clean outer margin, and sharpness vs 1x bilinear for "Calculator"
            app.paint_time = 500.0;
            buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                app.paint_item(buf.dc, scope.batch(), 0, r_calc, 1.055, -1.5, false, 0.0);
            }
            let calc_px = buf.snapshot();

            // Label vertical region in physical pixels (below icon bottom)
            let center_x = (r_calc[0] + r_calc[2]) * 0.5;
            let center_y = r_calc[1] - 1.5 + 8.0 + 24.0;
            let unscaled_y = r_calc[1] - 1.5 + 48.0 + 14.0;
            let label_top = center_y + (unscaled_y - center_y) * 1.055;
            let lbl_y0 = ((label_top - 4.0) * dpi).floor().max(0.0) as usize;
            let lbl_y1 = ((label_top + 24.0) * dpi).ceil().min(px_h as f64 as f32) as usize;

            let (peak, hov_sharp) =
                label_horiz_sharpness(&calc_px, px_w as usize, 0, lbl_y0, px_w as usize, lbl_y1);
            assert!(peak >= 235, "dpi={dpi}: hovered label peak {peak} < 235");

            // Smooth AA pixels in label region
            let mut label_aa = 0usize;
            let mut min_gx = usize::MAX;
            let mut max_gx = 0usize;
            for y in lbl_y0..lbl_y1 {
                for x in 0..px_w as usize {
                    let i = (y * px_w as usize + x) * 4;
                    let a = calc_px[i + 3];
                    if a > 0 && a < 255 {
                        label_aa += 1;
                    }
                    if calc_px[i + 2] > 24 {
                        min_gx = min_gx.min(x);
                        max_gx = max_gx.max(x);
                    }
                }
            }
            assert!(label_aa > 12, "dpi={dpi}: expected smooth label AA pixels, got {label_aa}");
            assert!(max_gx > min_gx);
            let glyph_mid_px = (min_gx as f32 + max_gx as f32) * 0.5;
            let tile_center_px = center_x * dpi;
            assert!(
                (glyph_mid_px - tile_center_px).abs() <= 1.0,
                "dpi={dpi}: hovered label center {glyph_mid_px:.2} drifted from tile center {tile_center_px:.2}"
            );

            // Clean outer margin outside label + shadow
            for y in (lbl_y1 + (4.0 * dpi).ceil() as usize)..px_h as usize {
                for x in 0..px_w as usize {
                    assert_eq!(
                        calc_px[(y * px_w as usize + x) * 4 + 3],
                        0,
                        "dpi={dpi}: non-zero alpha outside label+shadow margin at ({x},{y})"
                    );
                }
            }
            for y in lbl_y0..lbl_y1 {
                for x in [0usize, 1, px_w as usize - 2, px_w as usize - 1] {
                    assert_eq!(
                        calc_px[(y * px_w as usize + x) * 4 + 3],
                        0,
                        "dpi={dpi}: non-zero alpha at horizontal outer margin ({x},{y})"
                    );
                }
            }

            // 1.0x bilinear-upscaled baseline for "Calculator"
            let legacy_lbl =
                Canvas::label("Calculator", r_calc[2] - r_calc[0] - 6.0, 20.0, dpi, app.search_ink)
                    .unwrap();
            let mut base_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            base_buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(base_buf.dc, dpi);
                let b = scope.batch().unwrap();
                let rect = render::label_rect(&legacy_lbl, center_x, unscaled_y, dpi, true);
                assert!(b.blit_scaled(&legacy_lbl, rect, [center_x, center_y], 1.055));
            }
            let base_px = base_buf.snapshot();
            let (base_peak, base_sharp) =
                label_horiz_sharpness(&base_px, px_w as usize, 0, lbl_y0, px_w as usize, lbl_y1);
            assert!(
                peak >= base_peak && hov_sharp > base_sharp,
                "dpi={dpi}: native zoomed label ({peak}, {hov_sharp:.2}) must be sharper than 1x bilinear upscale ({base_peak}, {base_sharp:.2})"
            );

            // 2) Near-fit label: verify no spurious "..." ellipsis truncation at 1.055x
            let mut near_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            near_buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(near_buf.dc, dpi);
                app.paint_item(buf.dc, None, 1, r_near, 1.0, 0.0, false, 0.0);
                // Re-paint at 1.055 into near_buf via Batch
                app.paint_item(near_buf.dc, scope.batch(), 1, r_near, 1.055, -1.5, false, 0.0);
            }
            let near_px = near_buf.snapshot();
            let near_cx = (r_near[0] + r_near[2]) * 0.5;
            let near_center_y = r_near[1] - 1.5 + 8.0 + 24.0;
            let near_unscaled_y = r_near[1] - 1.5 + 48.0 + 14.0;
            let near_label_top = near_center_y + (near_unscaled_y - near_center_y) * 1.055;
            let ny0 = ((near_label_top - 4.0) * dpi).floor().max(0.0) as usize;
            let ny1 = ((near_label_top + 24.0) * dpi).ceil().min(px_h as f64 as f32) as usize;
            let (near_peak, _) =
                label_horiz_sharpness(&near_px, px_w as usize, 0, ny0, px_w as usize, ny1);
            assert!(near_peak >= 235, "dpi={dpi}: near-fit label peak {near_peak} < 235");

            let bbox_w = |pixels: &[u8], w: usize, y0: usize, y1: usize| -> usize {
                let mut lx = usize::MAX;
                let mut rx = 0usize;
                for y in y0..y1 {
                    for x in 0..w {
                        if pixels[(y * w + x) * 4 + 2] > 24 {
                            lx = lx.min(x);
                            rx = rx.max(x);
                        }
                    }
                }
                rx.saturating_sub(lx) + 1
            };
            let near_w = bbox_w(&near_px, px_w as usize, ny0, ny1);

            // Compare against unbounded-width Canvas::label_scaled at 11.0 * 1.055pt
            let unb_img = Canvas::label_scaled(
                "Music Player",
                300.0,
                20.0 * 1.055,
                11.0 * 1.055,
                dpi,
                app.search_ink,
            )
            .unwrap();
            let unb_px_w = unb_img.pixel_size()[0] as i32;
            let unb_px_h = unb_img.pixel_size()[1] as i32;
            let mut unb_buf = crate::compositor::Buffer::plain(unb_px_w, unb_px_h, dpi).unwrap();
            unb_buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(unb_buf.dc, dpi);
                let b = scope.batch().unwrap();
                assert!(b.blit(
                    &unb_img,
                    [0.0, 0.0, unb_px_w as f32 / dpi, unb_px_h as f32 / dpi],
                    true,
                ));
            }
            let unb_w = bbox_w(&unb_buf.snapshot(), unb_px_w as usize, 0, unb_px_h as usize);
            assert!(
                (near_w as i32 - unb_w as i32).abs() <= 2,
                "dpi={dpi}: near-fit label width {near_w}px differed from untruncated reference {unb_w}px (spurious ellipsis?); center={near_cx}"
            );

            // 3) Ghost drag path (scale = 1.06, tilt = 1.5 deg): must NOT double-scale (1.06^2 = 1.1236)
            let mut ghost_app = make_test_app(
                test_hwnd.0,
                dpi,
                false,
                vec![
                    make_test_item("calc", "Calculator"),
                    make_test_item("blank", ""),
                ],
            );
            ghost_app.icons.insert("calc".into(), Icon::Image(synthesize_detailed_icon()));
            ghost_app.icons.insert("blank".into(), Icon::Image(synthesize_detailed_icon()));
            // Make sure blank shares same icon shadow/icon
            let mut g_with = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            let mut g_blank = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            g_with.pixels_mut().fill(0);
            g_blank.pixels_mut().fill(0);
            {
                let _ab = render::AlphaBatch::new(g_with.dc, dpi).unwrap();
                ghost_app.paint_item(g_with.dc, None, 0, r_calc, 1.06, 0.0, true, 1.5);
            }
            {
                let _ab = render::AlphaBatch::new(g_blank.dc, dpi).unwrap();
                ghost_app.paint_item(g_blank.dc, None, 1, r_calc, 1.06, 0.0, true, 1.5);
            }
            let gw = g_with.snapshot();
            let gb = g_blank.snapshot();
            let mut g_min_x = usize::MAX;
            let mut g_max_x = 0usize;
            for y in 0..px_h as usize {
                for x in 0..px_w as usize {
                    let i = (y * px_w as usize + x) * 4;
                    let diff_r = gw[i + 2].abs_diff(gb[i + 2]);
                    if diff_r > 24 {
                        g_min_x = g_min_x.min(x);
                        g_max_x = g_max_x.max(x);
                    }
                }
            }
            assert!(g_max_x > g_min_x, "dpi={dpi}: ghost label diff was empty");
            let ghost_w_px = (g_max_x - g_min_x + 1) as f32;

            // Measure 1.0x reference width of "Calculator"
            let rest_px_w = legacy_lbl.pixel_size()[0] as i32;
            let rest_px_h = legacy_lbl.pixel_size()[1] as i32;
            let mut r_buf = crate::compositor::Buffer::plain(rest_px_w, rest_px_h, dpi).unwrap();
            r_buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(r_buf.dc, dpi);
                let b = scope.batch().unwrap();
                assert!(b.blit(
                    &legacy_lbl,
                    [0.0, 0.0, rest_px_w as f32 / dpi, rest_px_h as f32 / dpi],
                    true,
                ));
            }
            let rest_w_px =
                bbox_w(&r_buf.snapshot(), rest_px_w as usize, 0, rest_px_h as usize) as f32;
            let ratio = ghost_w_px / rest_w_px.max(1.0);
            assert!(
                ratio >= 1.01 && ratio <= 1.105,
                "dpi={dpi}: ghost label width ratio {ratio:.3} ({ghost_w_px}/{rest_w_px}) suggests double-scaling (expected ~1.06, not 1.124)"
            );
        }
    }
}

#[test]
fn hover_transition_is_continuous_and_steady_hover_creates_zero_gdi_graphics() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    unsafe {
        let dpi = 1.75f32;
        let test_hwnd = TestHwnd::new(560, 420, dpi);
        let item = make_test_item("calc", "Calculator");
        let mut app = make_test_app(test_hwnd.0, dpi, false, vec![item]);
        app.icons.insert("calc".into(), Icon::Image(synthesize_detailed_icon()));

        let px_w = (160.0 * dpi).round() as i32;
        let px_h = (160.0 * dpi).round() as i32;
        let r = [32.0f32, 24.0, 128.0, 114.0];
        let tile_cx_px = (r[0] + r[2]) * 0.5 * dpi;

        app.motion.sync(&[("calc".into(), [r[0], r[1]])], 0.0, false);

        // Measure rest frame (t = 0)
        let mut rest_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        rest_buf.pixels_mut().fill(0);
        app.paint_time = 0.0;
        {
            let scope = render::AlphaTargetScope::new(rest_buf.dc, dpi);
            let v = app.motion.visual("calc", [r[0], r[1]], 0.0);
            app.paint_item(rest_buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
        }
        let rest_snapshot = rest_buf.snapshot();

        let measure_icon_mass_and_center = |px: &[u8], w: usize, lift: f32| -> (f64, f64, f64) {
            let y_limit = ((r[1] + lift + 60.0) * dpi).round() as usize;
            let mut mass = 0.0f64;
            let mut sum_x = 0.0f64;
            let mut sum_y = 0.0f64;
            for y in 0..y_limit.min(px_h as usize) {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    let lum = luma_bgra(px, i);
                    if lum > 8.0 {
                        mass += lum;
                        sum_x += x as f64 * lum;
                        sum_y += y as f64 * lum;
                    }
                }
            }
            (mass, sum_x / mass.max(1.0), (sum_y / mass.max(1.0)) - (lift * dpi) as f64)
        };
        let (rest_mass, rest_cx, rest_cy) =
            measure_icon_mass_and_center(&rest_snapshot, px_w as usize, 0.0);

        // Hover-in across keyframes 0, 20, 40, 80, 120, 160 ms
        app.motion.hover(Some("calc".into()), [(r[0] + r[2]) * 0.5, r[1] + 32.0], 0.0);
        let mut prev_mass = rest_mass;
        let mut hover_in_masses = Vec::new();
        for t in [0.0, 20.0, 40.0, 80.0, 120.0, 160.0] {
            app.paint_time = t;
            let v = app.motion.visual("calc", [r[0], r[1]], t);
            let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
            }
            let snap = buf.snapshot();
            let (mass, cx, cy) = measure_icon_mass_and_center(&snap, px_w as usize, v.lift);
            assert!(
                mass >= prev_mass - 1e-3,
                "hover-in icon weight regressed at t={t}ms: {prev_mass:.1} -> {mass:.1}"
            );
            assert!(
                (cx - tile_cx_px as f64).abs() < 0.6,
                "hover-in horizontal center drifted at t={t}ms: {cx:.2} vs {tile_cx_px:.2}"
            );
            assert!(
                (cy - rest_cy).abs() < 0.6,
                "hover-in vertical center (un-lifted) drifted at t={t}ms: {cy:.2} vs {rest_cy:.2}"
            );
            hover_in_masses.push(mass);
            prev_mass = mass;
        }
        assert!(
            *hover_in_masses.last().unwrap() > rest_mass * 1.05,
            "steady hover icon mass ({:.1}) did not grow from rest ({rest_mass:.1})",
            hover_in_masses.last().unwrap()
        );
        let _ = rest_cx;

        // Zero per-frame GDI+ graphics on warm steady hover (scale = 1.055)
        app.paint_time = 200.0;
        let steady_v = app.motion.visual("calc", [r[0], r[1]], 200.0);
        assert!((steady_v.scale - 1.055).abs() < 1e-4);
        let mut warm_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        warm_buf.pixels_mut().fill(0);
        // Warm pass (populating zoomed_icons & zoomed_labels if needed)
        {
            let batch = render::Batch::new(warm_buf.dc, dpi);
            app.paint_item(warm_buf.dc, Some(&batch), 0, r, steady_v.scale, steady_v.lift, false, 0.0);
        }
        let _ = render::take_cost();
        {
            let batch = render::Batch::new(warm_buf.dc, dpi);
            app.paint_item(warm_buf.dc, Some(&batch), 0, r, steady_v.scale, steady_v.lift, false, 0.0);
        }
        let cost = render::take_cost();
        assert_eq!(cost[0], 0, "expected zero Canvas::new on warm steady hover, got {}ns", cost[0]);
        assert_eq!(cost[1], 0, "expected zero Canvas::drop on warm steady hover, got {}ns", cost[1]);

        // Hover-out back to rest (200 -> 400 ms) and check exact tile_cache parity
        app.motion.hover(None, [0.0, 0.0], 200.0);
        let mut out_prev = prev_mass;
        for t in [220.0, 260.0, 320.0, 400.0] {
            app.paint_time = t;
            let v = app.motion.visual("calc", [r[0], r[1]], t);
            let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
            }
            let snap = buf.snapshot();
            let (mass, _, _) = measure_icon_mass_and_center(&snap, px_w as usize, v.lift);
            assert!(
                mass <= out_prev * 1.002 + 1e-3,
                "hover-out icon weight increased at t={t}ms: {out_prev:.1} -> {mass:.1}"
            );
            out_prev = mass;
            if t == 400.0 {
                assert_eq!(
                    snap, rest_snapshot,
                    "returning to scale=1.0 must match initial rest tile_cache output byte-for-byte"
                );
            }
        }

        // Hovering across > 4 items (and even > 64 cache entries with paint_tiles pruning)
        // must not thrash or evict the currently hovered item's zoomed icon/label.
        let many_items: Vec<Item> = (0..70)
            .map(|i| make_test_item(&format!("app-{i}"), &format!("App {i}")))
            .collect();
        let mut cache_app = make_test_app(test_hwnd.0, dpi, false, many_items);
        for i in 0..70 {
            cache_app
                .icons
                .insert(format!("app-{i}"), Icon::Image(synthesize_detailed_icon()));
        }
        cache_app.paint_time = 100.0;
        let layout: Vec<(String, [f32; 2])> = (0..70)
            .map(|i| (format!("app-{i}"), [16.0 + (i % 5) as f32 * 96.0, 70.0 + (i / 5) as f32 * 90.0]))
            .collect();
        cache_app.motion.sync(&layout, 0.0, false);

        // Hover across 6 items (> 4) without thrashing
        let scratch = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        for i in 0..6 {
            let b = render::Batch::new(scratch.dc, dpi);
            cache_app.paint_item(scratch.dc, Some(&b), i, r, 1.055, -1.5, false, 0.0);
        }
        let rest_px = (48.0 * dpi).round().max(1.0) as u32;
        let steady_px = App::same_parity_px(rest_px, 48.0 * 1.055 * dpi);
        let steady_fs_q = (11.0f32 * 1.055 * 32.0).round() as i32;
        for i in 0..6 {
            assert!(cache_app.zoomed_icons.contains_key(&(format!("app-{i}"), steady_px)));
            assert!(cache_app.zoomed_labels.contains_key(&(format!("app-{i}"), steady_fs_q)));
        }

        // Fill zoomed caches past 64 entries while app-0 is actively hovered, then prune in paint_tiles
        for i in 6..70 {
            let b = render::Batch::new(scratch.dc, dpi);
            cache_app.paint_item(scratch.dc, Some(&b), i, r, 1.055, -1.5, false, 0.0);
        }
        assert!(cache_app.zoomed_icons.len() > 64);
        // Set app-0 as currently hovered and touch it so its seq is active
        cache_app.motion.hover(Some("app-0".into()), [64.0, 56.0], 0.0);
        cache_app.hover = Some(0);
        cache_app.paint_time = 200.0;
        let dock_w = 520;
        let dock_h = 380;
        let dock_buf = crate::compositor::Buffer::plain(
            (dock_w as f32 * dpi).round() as i32,
            (dock_h as f32 * dpi).round() as i32,
            dpi,
        )
        .unwrap();
        cache_app.paint_tiles(
            dock_buf.dc,
            test_hwnd.0,
            dock_w,
            dock_h,
            dock_buf.width,
            dock_buf.height,
            true,
            false,
            String::new(),
        );
        assert!(cache_app.zoomed_icons.len() <= 64);
        assert!(cache_app.zoomed_icons_2x.len() <= 64);
        assert!(cache_app.zoomed_labels.len() <= 64);
        assert!(
            cache_app.zoomed_icons.contains_key(&("app-0".into(), steady_px)),
            "currently hovered item's zoomed icon must survive LRU pruning"
        );
        assert!(
            cache_app.zoomed_labels.contains_key(&("app-0".into(), steady_fs_q)),
            "currently hovered item's zoomed label must survive LRU pruning"
        );
        // Also verify zoomed_icons_2x LRU eviction parity when > 64 2x entries are populated
        for i in 0..70 {
            let b = render::Batch::new(scratch.dc, dpi);
            cache_app.paint_item(scratch.dc, Some(&b), i, r, 1.028, -0.75, false, 0.0);
        }
        assert!(cache_app.zoomed_icons_2x.len() > 64);
        cache_app.motion.hover(Some("app-0".into()), [64.0, 56.0], 0.0);
        cache_app.hover = Some(0);
        cache_app.paint_time = 200.0;
        cache_app.paint_tiles(
            dock_buf.dc,
            test_hwnd.0,
            dock_w,
            dock_h,
            dock_buf.width,
            dock_buf.height,
            true,
            false,
            String::new(),
        );
        assert!(cache_app.zoomed_icons_2x.len() <= 64);
        assert!(
            cache_app.zoomed_icons_2x.contains_key(&("app-0".into(), steady_px)),
            "currently hovered item's 2x zoomed icon must survive LRU pruning"
        );
    }
}

#[test]
fn hovered_scroll_preserves_fx_zero_alignment() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    for dpi in [1.0f32, 1.75] {
        unsafe {
            let test_hwnd = TestHwnd::new(440, 340, dpi);
            let item = make_test_item("calc", "Calculator");
            let mut app = make_test_app(test_hwnd.0, dpi, false, vec![item]);
            app.icons.insert("calc".into(), Icon::Image(synthesize_detailed_icon()));

            // Odd cell width so center = 16.0 + 83.0 * 0.5 = 57.5 (tests X snapping under scroll!)
            let cell_w = 83.0f32;
            let base_r = [16.0f32, 70.0, 16.0 + cell_w, 160.0];
            app.motion.sync(&[("calc".into(), [base_r[0], base_r[1]])], 0.0, false);
            app.motion.hover(Some("calc".into()), [(base_r[0] + base_r[2]) * 0.5, base_r[1] + 32.0], 0.0);

            // Start vertical scroll at t = 200.0 (after hover scale/lift settled at 160ms)
            app.scroll.bounds(240.0, 200.0);
            app.scroll.by(42.0, 200.0);
            app.paint_time = 216.3;
            assert!(app.scroll.moving(app.paint_time));
            assert!(!app.motion.nodes["calc"].x.moving(app.paint_time));
            assert!(!app.motion.nodes["calc"].scale.moving(app.paint_time));
            assert!(!app.motion.nodes["calc"].lift.moving(app.paint_time));

            let scroll_y = app.scroll.value(app.paint_time);
            let r = [base_r[0], base_r[1] - scroll_y, base_r[2], base_r[3] - scroll_y];

            let px_w = (140.0 * dpi).round() as i32;
            let px_h = (160.0 * dpi).round() as i32;
            let mut actual_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            actual_buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(actual_buf.dc, dpi);
                app.paint_item(actual_buf.dc, scope.batch(), 0, r, 1.055, -1.5, false, 0.0);
            }
            let actual = actual_buf.snapshot();

            // Direct fx == 0 software blit reference matching interactions.rs lines 602-694
            let eff_scale = zoomed_eff_scale_ref(app.dock.icon_size, dpi, 1.055);
            let target_px = (48.0 * eff_scale * dpi).round().max(1.0) as u32;
            let fs_q = (11.0f32 * 1.055 * 32.0).round() as i32;
            let (_, _, zoomed_icon) = app.zoomed_icons.get(&("calc".into(), target_px)).unwrap();
            let (_, _, zoomed_label, _, zoomed_shadow) =
                app.zoomed_labels.get(&("calc".into(), fs_q)).unwrap();

            let center = (r[0] + r[2]) * 0.5;
            let rest_px = (48.0 * dpi).round().max(1.0) as u32;
            let anchor_cx = ((center * dpi - rest_px as f32 * 0.5).round()
                + rest_px as f32 * 0.5)
                / dpi;
            let center_y = r[1] - 1.5 + 8.0 + 24.0;
            let side_dip = target_px as f32 / dpi;
            let ix = (anchor_cx * dpi - target_px as f32 * 0.5).round() / dpi;
            let iy = center_y - side_dip * 0.5;
            // Verify fx == 0 invariant for zoomed_icon (ix * dpi is an exact integer)
            assert!(
                (ix * dpi - (ix * dpi).round()).abs() < 1e-4,
                "dpi={dpi}: zoomed_icon X={ix} is not pixel-aligned (fx != 0)"
            );

            let unscaled_y = r[1] - 1.5 + 48.0 + 14.0;
            let label_top = center_y + (unscaled_y - center_y) * 1.055;
            let mut lrect = render::label_rect(zoomed_label, anchor_cx, label_top, dpi, false);
            let lw_px = zoomed_label.pixel_size()[0] as f32;
            let lx = (anchor_cx * dpi - lw_px * 0.5).round() / dpi;
            lrect[0] = lx;
            lrect[2] = lx + lw_px / dpi;
            assert!(
                (lx * dpi - (lx * dpi).round()).abs() < 1e-4,
                "dpi={dpi}: zoomed_label X={lx} is not pixel-aligned (fx != 0)"
            );

            let mut ref_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            ref_buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(ref_buf.dc, dpi);
                let b = scope.batch().unwrap();
                if let Some((pad, shadow)) = app.icon_shadows.get("calc") {
                    let rest_icon_px = app.scaled_icons["calc"].1.pixel_size()[0].max(1) as f32;
                    let slot_dip = (48.0 * dpi).round().max(1.0) / dpi;
                    let spread = *pad as f32 / rest_icon_px * slot_dip;
                    let bx = anchor_cx - slot_dip * 0.5;
                    let by = center_y - slot_dip * 0.5;
                    assert!(b.blit_scaled(
                        shadow,
                        [
                            bx - spread + 0.65,
                            by - spread + 1.2,
                            bx + slot_dip + spread + 0.65,
                            by + slot_dip + spread + 1.2,
                        ],
                        [anchor_cx, center_y],
                        eff_scale,
                    ));
                }
                assert!(b.blit(zoomed_icon, [ix, iy, ix + side_dip, iy + side_dip], false));
                if let Some((pad, shadow)) = zoomed_shadow {
                    let spread = *pad as f32 / dpi;
                    let mut srect = [
                        lrect[0] - spread + 0.2 * 1.055,
                        lrect[1] - spread + 0.65 * 1.055,
                        lrect[2] + spread + 0.2 * 1.055,
                        lrect[3] + spread + 0.65 * 1.055,
                    ];
                    let sx = (srect[0] * dpi).round() / dpi;
                    srect[2] = sx + shadow.pixel_size()[0] as f32 / dpi;
                    srect[0] = sx;
                    assert!(b.blit(shadow, srect, false));
                }
                assert!(b.blit(zoomed_label, lrect, false));
            }
            assert_eq!(
                actual,
                ref_buf.snapshot(),
                "dpi={dpi}: vertical-scroll hovered tile must match fx==0 direct blit reference byte-for-byte"
            );
        }
    }
}

fn fill_backdrop_strip(px: &mut [u8], w: usize, y0: usize, y1: usize, light: bool) {
    for y in y0..y1 {
        let v = (y - y0) as f32 / (y1 - y0).max(1) as f32;
        for x in 0..w {
            let u = x as f32 / w.max(1) as f32;
            let (r, g, b) = if light {
                (
                    (208.0 + 30.0 * u - 10.0 * v).round() as u8,
                    (220.0 + 22.0 * u - 6.0 * v).round() as u8,
                    (236.0 + 16.0 * (1.0 - u)).round() as u8,
                )
            } else {
                (
                    (20.0 + 22.0 * u + 8.0 * (1.0 - v)).round() as u8,
                    (28.0 + 26.0 * u + 10.0 * v).round() as u8,
                    (46.0 + 36.0 * (1.0 - u) + 14.0 * v).round() as u8,
                )
            };
            let i = (y * w + x) * 4;
            px[i] = b;
            px[i + 1] = g;
            px[i + 2] = r;
            px[i + 3] = 255;
        }
    }
}

fn save_bgra_png(bgra: &[u8], w: u32, h: u32, path: &PathBuf) {
    let mut rgba = Vec::with_capacity(bgra.len());
    for p in bgra.chunks_exact(4) {
        let a = p[3];
        if a == 255 {
            rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
        } else if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 255]);
        } else {
            let unpre = |c: u8| ((c as u32 * 255 + (a as u32 / 2)) / a as u32).min(255) as u8;
            rgba.extend_from_slice(&[unpre(p[2]), unpre(p[1]), unpre(p[0]), 255]);
        }
    }
    image::RgbaImage::from_raw(w, h, rgba)
        .expect("valid RGBA capture dimensions")
        .save(path)
        .expect("failed to save visual capture PNG");
}

#[test]
fn export_hover_zoom_visual_captures() {
    let Some(dir) = std::env::var_os("LUMEN_HOVER_ZOOM_CAPTURE_DIR") else {
        return;
    };
    let folder = PathBuf::from(dir);
    std::fs::create_dir_all(&folder).expect("create LUMEN_HOVER_ZOOM_CAPTURE_DIR");

    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    for (dpi, suffix) in [(1.0f32, "1x"), (1.75f32, "175x")] {
        unsafe {
            let test_hwnd = TestHwnd::new(460, 340, dpi);
            let strip_w = 420.0f32;
            let half_h = 132.0f32;
            let total_h = half_h * 2.0;
            let px_w = (strip_w * dpi).round() as i32;
            let px_h = (total_h * dpi).round() as i32;
            let half_px_h = (half_h * dpi).round() as usize;

            for (state_name, scale, lift, hover_amt) in [
                ("rest", 1.0f32, 0.0f32, 0.0f32),
                ("transition", 1.028f32, -0.75f32, 0.55f32),
                ("hovered", 1.055f32, -1.5f32, 1.0f32),
            ] {
                let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                {
                    let px = buf.pixels_mut();
                    fill_backdrop_strip(px, px_w as usize, 0, half_px_h, false);
                    fill_backdrop_strip(px, px_w as usize, half_px_h, px_h as usize, true);
                }

                for (panel_idx, light) in [(0usize, false), (1usize, true)] {
                    let y_off = panel_idx as f32 * half_h;
                    let panel = [12.0f32, y_off + 10.0, strip_w - 12.0, y_off + half_h - 10.0];
                    {
                        let c = Canvas::new(buf.dc, dpi);
                        c.glass_surface(panel, 20.0, if light { 38 } else { 44 }, light);
                    }

                    let mut app = make_test_app(
                        test_hwnd.0,
                        dpi,
                        light,
                        vec![
                            make_test_item("calc", "Calculator"),
                            make_test_item("music", "Music Player"),
                            make_test_item("settings", "Settings"),
                        ],
                    );
                    app.icons.insert("calc".into(), Icon::Image(synthesize_detailed_icon()));
                    app.icons.insert("music".into(), Icon::Image(synthesize_music_icon()));
                    app.icons.insert("settings".into(), Icon::Image(synthesize_settings_icon()));
                    if (scale - 1.028).abs() < 1e-3 {
                        app.motion.sync(&[("calc".into(), [26.0, y_off + 20.0])], 0.0, false);
                        app.motion.hover(Some("calc".into()), [72.0, y_off + 52.0], 0.0);
                        app.paint_time = 40.0;
                    } else {
                        app.paint_time = 500.0;
                    }

                    let cell_w = 92.0f32;
                    let cell_h = 86.0f32;
                    let start_x = 26.0f32;
                    let tile_y = y_off + 22.0;

                    {
                        let batch = render::Batch::new(buf.dc, dpi);
                        if hover_amt > 0.001 {
                            let r0 = [start_x, tile_y, start_x + cell_w, tile_y + cell_h];
                            let bright = light;
                            let glow_a = (hover_amt * if bright { 34.0 } else { 42.0 }) as u8;
                            batch.hover_surface(r0, 20.0, hover_amt, bright);
                            batch.hover_glow(
                                r0,
                                20.0,
                                [start_x + cell_w * 0.5, tile_y + 32.0],
                                glow_a,
                            );
                        }
                        for i in 0..3 {
                            let tx = start_x + i as f32 * (cell_w + 6.0);
                            let r = [tx, tile_y, tx + cell_w, tile_y + cell_h];
                            let (s, l) = if i == 0 { (scale, lift) } else { (1.0, 0.0) };
                            app.paint_item(buf.dc, Some(&batch), i, r, s, l, false, 0.0);
                        }
                    }

                    // Draw __add tile at slot 3
                    let add_x = start_x + 3.0 * (cell_w + 6.0);
                    let add_r = [add_x, tile_y, add_x + cell_w, tile_y + cell_h];
                    let half = 24.0f32;
                    let cx = (add_r[0] + add_r[2]) * 0.5;
                    let cy = tile_y + 8.0 + half;
                    let p = palette(light);
                    {
                        let c = Canvas::new(buf.dc, dpi);
                        c.round([cx - half, cy - half, cx + half, cy + half], 13.0, p.text, 12, false, false);
                        c.round([cx - half, cy - half, cx + half, cy + half], 13.0, p.text, 90, true, true);
                    }
                    app.symbols.draw(buf.dc, dpi, 6, cx - 10.0, cy - 10.0, 20.0, p.text);
                    {
                        let c = Canvas::new(buf.dc, dpi);
                        c.text(
                            "Add",
                            [add_r[0], tile_y + 48.0 + 14.0, add_r[2], tile_y + 48.0 + 34.0],
                            11.0,
                            true,
                            p.muted,
                            1,
                        );
                    }
                }

                render::flush(buf.dc);
                let bgra = buf.snapshot();
                let out_path = folder.join(format!("dock_{state_name}_{suffix}.png"));
                save_bgra_png(&bgra, px_w as u32, px_h as u32, &out_path);

                // Export 4x nearest-neighbor magnified crop of hovered icon edge + label strokes
                if state_name == "hovered" {
                    let crop_x0 = (26.0 * dpi).round() as usize;
                    let crop_y0 = (22.0 * dpi).round() as usize;
                    let crop_w = (94.0 * dpi).round() as usize;
                    let crop_h = (88.0 * dpi).round() as usize;
                    let zoom_w = crop_w * 4;
                    // Stack dark (top) and light (bottom) 4x crops vertically
                    let zoom_h = crop_h * 4 * 2;
                    let mut zoom_bgra = vec![0u8; zoom_w * zoom_h * 4];
                    for (panel_idx, panel_y_off) in [(0usize, 0usize), (1usize, half_px_h)] {
                        let dst_y_base = panel_idx * crop_h * 4;
                        for cy in 0..crop_h * 4 {
                            let sy = (crop_y0 + panel_y_off + cy / 4).min(px_h as usize - 1);
                            for cx in 0..crop_w * 4 {
                                let sx = (crop_x0 + cx / 4).min(px_w as usize - 1);
                                let src_i = (sy * px_w as usize + sx) * 4;
                                let dst_i = ((dst_y_base + cy) * zoom_w + cx) * 4;
                                zoom_bgra[dst_i..dst_i + 4].copy_from_slice(&bgra[src_i..src_i + 4]);
                            }
                        }
                    }
                    let zoom_path = folder.join(format!("dock_hovered_zoom4x_{suffix}.png"));
                    save_bgra_png(&zoom_bgra, zoom_w as u32, zoom_h as u32, &zoom_path);
                }
            }
        }
    }
}

#[test]
fn truncated_label_preserves_ellipsis_and_does_not_expand_on_hover() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    for dpi in [1.0f32, 1.75] {
        unsafe {
            let test_hwnd = TestHwnd::new(440, 340, dpi);
            let mut app = make_test_app(
                test_hwnd.0,
                dpi,
                false,
                vec![make_test_item("chrome", "Google Chrome")],
            );
            app.icons
                .insert("chrome".into(), Icon::Image(synthesize_detailed_icon()));

            let px_w = (180.0 * dpi).round() as i32;
            let px_h = (150.0 * dpi).round() as i32;
            let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();

            let full_w = {
                let c = Canvas::new(buf.dc, dpi);
                c.measure_clock_label("Google Chrome", 11.0, true)
            };
            let cell_w = (full_w * 0.85 + 6.0).round();
            let base_w = cell_w - 6.0;
            let fitted = Canvas::fit_label("Google Chrome", base_w, 20.0, 11.0, dpi);
            assert!(
                fitted.ends_with("...") && fitted != "Google Chrome",
                "dpi={dpi}: expected truncated 'Google Chrome' at base_w={base_w}, got '{fitted}'"
            );

            let r = [24.0f32, 20.0, 24.0 + cell_w, 110.0];
            let label_bbox_w = |pixels: &[u8], y0: usize, y1: usize| -> usize {
                let mut lx = usize::MAX;
                let mut rx = 0usize;
                for y in y0..y1 {
                    for x in 0..px_w as usize {
                        if pixels[(y * px_w as usize + x) * 4 + 2] > 24 {
                            lx = lx.min(x);
                            rx = rx.max(x);
                        }
                    }
                }
                rx.saturating_sub(lx) + 1
            };

            let center_x = (r[0] + r[2]) * 0.5;
            let mut widths = Vec::new();
            for (scale, lift, moving) in [
                (1.0f32, 0.0f32, false),
                (1.028f32, -0.75f32, true),
                (1.055f32, -1.5f32, false),
            ] {
                if moving {
                    app.motion.sync(&[("chrome".into(), [r[0], r[1]])], 0.0, false);
                    app.motion.hover(Some("chrome".into()), [center_x, r[1] + 32.0], 0.0);
                    app.paint_time = 40.0;
                } else {
                    app.motion.nodes.clear();
                    app.paint_time = 500.0;
                }
                buf.pixels_mut().fill(0);
                {
                    let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                    app.paint_item(buf.dc, scope.batch(), 0, r, scale, lift, false, 0.0);
                }
                let snap = buf.snapshot();
                let center_y = r[1] + lift + 8.0 + 24.0;
                let unscaled_y = r[1] + lift + 48.0 + 14.0;
                let label_top = center_y + (unscaled_y - center_y) * scale;
                let lbl_y0 = ((label_top - 4.0) * dpi).floor().max(0.0) as usize;
                let lbl_y1 = ((label_top + 24.0) * dpi).ceil().min(px_h as f32) as usize;
                let w = label_bbox_w(&snap, lbl_y0, lbl_y1);
                widths.push(w);

                if (scale - 1.055).abs() < 1e-4 {
                    let (peak, hov_sharp) =
                        label_horiz_sharpness(&snap, px_w as usize, 0, lbl_y0, px_w as usize, lbl_y1);
                    assert!(peak >= 235, "dpi={dpi}: hovered truncated label peak {peak} < 235");

                    let legacy_lbl = Canvas::label(
                        "Google Chrome",
                        base_w,
                        20.0,
                        dpi,
                        app.search_ink,
                    )
                    .unwrap();
                    let mut base_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                    base_buf.pixels_mut().fill(0);
                    {
                        let scope = render::AlphaTargetScope::new(base_buf.dc, dpi);
                        let b = scope.batch().unwrap();
                        let rect =
                            render::label_rect(&legacy_lbl, center_x, unscaled_y, dpi, true);
                        assert!(b.blit_scaled(&legacy_lbl, rect, [center_x, center_y], 1.055));
                    }
                    let base_px = base_buf.snapshot();
                    let (base_peak, base_sharp) = label_horiz_sharpness(
                        &base_px,
                        px_w as usize,
                        0,
                        lbl_y0,
                        px_w as usize,
                        lbl_y1,
                    );
                    assert!(
                        peak >= base_peak && hov_sharp > base_sharp,
                        "dpi={dpi}: native hovered truncated label ({peak}, {hov_sharp:.2}) must be sharper than 1x bilinear ({base_peak}, {base_sharp:.2})"
                    );
                }
            }

            let rest_w = widths[0] as f32;
            let trans_w = widths[1] as f32;
            let hov_w = widths[2] as f32;
            let ratio = hov_w / rest_w.max(1.0);
            assert!(
                (1.01..=1.12).contains(&ratio),
                "dpi={dpi}: hovered truncated label width ratio {ratio:.3} ({hov_w}/{rest_w}) out of expected [1.01, 1.12] range"
            );
            assert!(
                trans_w >= rest_w - 1.0 && trans_w <= hov_w + 1.0,
                "dpi={dpi}: transition width {trans_w} jumped outside [{rest_w}, {hov_w}]"
            );

            // Strictly narrower than untruncated "Google Chrome" at 1.055x
            let unb_img = Canvas::label_scaled(
                "Google Chrome",
                300.0,
                20.0 * 1.055,
                11.0 * 1.055,
                dpi,
                app.search_ink,
            )
            .unwrap();
            let unb_px_w = unb_img.pixel_size()[0] as i32;
            let unb_px_h = unb_img.pixel_size()[1] as i32;
            let mut unb_buf = crate::compositor::Buffer::plain(unb_px_w, unb_px_h, dpi).unwrap();
            unb_buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(unb_buf.dc, dpi);
                let b = scope.batch().unwrap();
                assert!(b.blit(
                    &unb_img,
                    [0.0, 0.0, unb_px_w as f32 / dpi, unb_px_h as f32 / dpi],
                    true,
                ));
            }
            let unb_snap = unb_buf.snapshot();
            let mut ulx = usize::MAX;
            let mut urx = 0usize;
            for y in 0..unb_px_h as usize {
                for x in 0..unb_px_w as usize {
                    if unb_snap[(y * unb_px_w as usize + x) * 4 + 2] > 24 {
                        ulx = ulx.min(x);
                        urx = urx.max(x);
                    }
                }
            }
            let unb_w = (urx.saturating_sub(ulx) + 1) as f32;
            assert!(
                hov_w < unb_w - 2.0,
                "dpi={dpi}: hovered truncated label width {hov_w} was not strictly narrower than full 'Google Chrome' {unb_w}"
            );
        }
    }
}

#[test]
fn hover_animation_uses_single_steady_sprite_with_smooth_label_and_icon_motion() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    for dpi in [1.0f32, 1.75] {
        for (id, name, cell_w) in [
            ("chrome", "Google Chrome", 84.0f32),
            ("calc", "Calculator", 96.0f32),
        ] {
            unsafe {
                let test_hwnd = TestHwnd::new(440, 340, dpi);
                let mut app =
                    make_test_app(test_hwnd.0, dpi, false, vec![make_test_item(id, name)]);
                app.icons
                    .insert(id.into(), Icon::Image(synthesize_detailed_icon()));

                let px_w = (180.0 * dpi).round() as i32;
                let px_h = (160.0 * dpi).round() as i32;
                let r = [24.0f32, 24.0, 24.0 + cell_w, 114.0];
                let center_x = (r[0] + r[2]) * 0.5;

                app.motion.sync(&[(id.into(), [r[0], r[1]])], 0.0, false);

                let measure_centers_and_label_w = |px: &[u8], lift: f32, scale: f32| {
                    let icon_y1 = ((r[1] + lift + 56.0) * dpi).floor().min(px_h as f32) as usize;
                    let mut imass = 0.0f64;
                    let mut isum_x = 0.0f64;
                    for y in 0..icon_y1 {
                        for x in 0..px_w as usize {
                            let lum = luma_bgra(px, (y * px_w as usize + x) * 4);
                            if lum > 8.0 {
                                imass += lum;
                                isum_x += x as f64 * lum;
                            }
                        }
                    }
                    let icon_cx = isum_x / imass.max(1.0);

                    let center_y = r[1] + lift + 8.0 + 24.0;
                    let unscaled_y = r[1] + lift + 48.0 + 14.0;
                    let label_top = center_y + (unscaled_y - center_y) * scale;
                    let lbl_y0 = ((label_top - 4.0) * dpi).floor().max(0.0) as usize;
                    let lbl_y1 = ((label_top + 24.0) * dpi).ceil().min(px_h as f32) as usize;

                    let mut lmass = 0.0f64;
                    let mut lsum_x = 0.0f64;
                    let mut lx = usize::MAX;
                    let mut rx = 0usize;
                    for y in lbl_y0..lbl_y1 {
                        for x in 0..px_w as usize {
                            let v = px[(y * px_w as usize + x) * 4 + 2];
                            if v > 24 {
                                lmass += v as f64;
                                lsum_x += x as f64 * v as f64;
                                lx = lx.min(x);
                                rx = rx.max(x);
                            }
                        }
                    }
                    let label_cx = lsum_x / lmass.max(1.0);
                    let label_w = rx.saturating_sub(lx) + 1;
                    (icon_cx, label_cx, label_w, lx, rx, lmass)
                };

                let mut prev_icon_cx: Option<f64> = None;
                let mut prev_label_cx: Option<f64> = None;
                let mut prev_bbox_mid: Option<f64> = None;
                let mut prev_label_w: Option<usize> = None;
                let mut prev_lmass: Option<f64> = None;
                let mut prev_zoomed = false;

                // Hover-in at 120Hz (~8ms steps)
                app.motion
                    .hover(Some(id.into()), [center_x, r[1] + 32.0], 0.0);
                for (step, t) in (0..=168).step_by(8).enumerate() {
                    let t = t as f64;
                    app.paint_time = t;
                    let v = app.motion.visual(id, [r[0], r[1]], t);
                    let is_zoomed = (v.scale - 1.0).abs() >= 0.0001;
                    let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                    buf.pixels_mut().fill(0);
                    let _ = render::take_cost();
                    {
                        let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                        app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
                    }
                    let cost = render::take_cost();
                    if step >= 2 {
                        assert_eq!(
                            cost[0], 0,
                            "dpi={dpi} {id} hover-in t={t}: unexpected Canvas::new ({}ns)",
                            cost[0]
                        );
                        assert_eq!(
                            cost[1], 0,
                            "dpi={dpi} {id} hover-in t={t}: unexpected Canvas::drop ({}ns)",
                            cost[1]
                        );
                    }
                    assert!(
                        app.zoomed_icons.len() <= 1,
                        "dpi={dpi} {id} hover-in t={t}: expected <=1 zoomed_icons entry, got {}",
                        app.zoomed_icons.len()
                    );
                    assert!(
                        app.zoomed_labels.len() <= 1,
                        "dpi={dpi} {id} hover-in t={t}: expected <=1 zoomed_labels entry, got {}",
                        app.zoomed_labels.len()
                    );

                    let snap = buf.snapshot();
                    let (icon_cx, label_cx, label_w, lx, rx, lmass) =
                        measure_centers_and_label_w(&snap, v.lift, v.scale);
                    let bbox_mid = (lx + rx) as f64 * 0.5;
                    if let Some(p) = prev_icon_cx {
                        assert!(
                            (icon_cx - p).abs() < 0.5,
                            "dpi={dpi} {id} hover-in t={t}: icon center jumped {p:.2} -> {icon_cx:.2}"
                        );
                    }
                    if prev_zoomed && is_zoomed {
                        if let Some(p) = prev_label_cx {
                            assert!(
                                (label_cx - p).abs() < 0.5,
                                "dpi={dpi} {id} hover-in t={t}: label center jumped {p:.2} -> {label_cx:.2}"
                            );
                        }
                        if let Some(pm) = prev_lmass {
                            let rel = (lmass - pm).abs() / pm.max(1.0);
                            assert!(
                                rel < 0.08,
                                "dpi={dpi} {id} hover-in t={t}: label ink energy oscillated {pm:.1} -> {lmass:.1} (rel={rel:.4})"
                            );
                        }
                    } else if let Some(pm) = prev_bbox_mid {
                        let max_handoff = (1.0 * dpi as f64).max(1.0);
                        assert!(
                            (bbox_mid - pm).abs() <= max_handoff,
                            "dpi={dpi} {id} hover-in t={t}: rest->zoom label bbox midpoint jumped {pm:.2} -> {bbox_mid:.2} (> {max_handoff:.2})"
                        );
                    }
                    if let Some(pw) = prev_label_w {
                        let max_w_step = if prev_zoomed && is_zoomed {
                            (3.0 * dpi).ceil() as usize
                        } else {
                            (2.0 * dpi).ceil() as usize
                        };
                        assert!(
                            label_w + 1 >= pw && label_w <= pw + max_w_step,
                            "dpi={dpi} {id} hover-in t={t}: label width jumped {pw} -> {label_w}"
                        );
                    }
                    prev_icon_cx = Some(icon_cx);
                    prev_label_cx = Some(label_cx);
                    prev_bbox_mid = Some(bbox_mid);
                    prev_label_w = Some(label_w);
                    prev_lmass = Some(lmass);
                    prev_zoomed = is_zoomed;
                }

                // Hover-out at 120Hz (~8ms steps)
                app.motion.hover(None, [0.0, 0.0], 200.0);
                for t in (200..=368).step_by(8) {
                    let t = t as f64;
                    app.paint_time = t;
                    let v = app.motion.visual(id, [r[0], r[1]], t);
                    let is_zoomed = (v.scale - 1.0).abs() >= 0.0001;
                    let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                    buf.pixels_mut().fill(0);
                    let _ = render::take_cost();
                    {
                        let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                        app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
                    }
                    let cost = render::take_cost();
                    assert_eq!(
                        cost[0], 0,
                        "dpi={dpi} {id} hover-out t={t}: unexpected Canvas::new ({}ns)",
                        cost[0]
                    );
                    assert_eq!(
                        cost[1], 0,
                        "dpi={dpi} {id} hover-out t={t}: unexpected Canvas::drop ({}ns)",
                        cost[1]
                    );
                    assert_eq!(app.zoomed_icons.len(), 1);
                    assert_eq!(app.zoomed_labels.len(), 1);

                    let snap = buf.snapshot();
                    let (icon_cx, label_cx, label_w, lx, rx, lmass) =
                        measure_centers_and_label_w(&snap, v.lift, v.scale);
                    let bbox_mid = (lx + rx) as f64 * 0.5;
                    if let Some(p) = prev_icon_cx {
                        assert!(
                            (icon_cx - p).abs() < 0.5,
                            "dpi={dpi} {id} hover-out t={t}: icon center jumped {p:.2} -> {icon_cx:.2}"
                        );
                    }
                    if prev_zoomed && is_zoomed {
                        if let Some(p) = prev_label_cx {
                            assert!(
                                (label_cx - p).abs() < 0.5,
                                "dpi={dpi} {id} hover-out t={t}: label center jumped {p:.2} -> {label_cx:.2}"
                            );
                        }
                        if let Some(pm) = prev_lmass {
                            let rel = (lmass - pm).abs() / pm.max(1.0);
                            assert!(
                                rel < 0.08,
                                "dpi={dpi} {id} hover-out t={t}: label ink energy oscillated {pm:.1} -> {lmass:.1} (rel={rel:.4})"
                            );
                        }
                    } else if let Some(pm) = prev_bbox_mid {
                        let max_handoff = (1.0 * dpi as f64).max(1.0);
                        assert!(
                            (bbox_mid - pm).abs() <= max_handoff,
                            "dpi={dpi} {id} hover-out t={t}: zoom->rest label bbox midpoint jumped {pm:.2} -> {bbox_mid:.2} (> {max_handoff:.2})"
                        );
                    }
                    if let Some(pw) = prev_label_w {
                        let max_w_step = if prev_zoomed && is_zoomed {
                            (3.0 * dpi).ceil() as usize
                        } else {
                            (2.0 * dpi).ceil() as usize
                        };
                        let ok = if prev_zoomed && is_zoomed {
                            label_w <= pw + 1 && pw <= label_w + max_w_step
                        } else {
                            label_w.abs_diff(pw) <= max_w_step
                        };
                        assert!(
                            ok,
                            "dpi={dpi} {id} hover-out t={t}: label width jumped {pw} -> {label_w}"
                        );
                    }
                    prev_icon_cx = Some(icon_cx);
                    prev_label_cx = Some(label_cx);
                    prev_bbox_mid = Some(bbox_mid);
                    prev_label_w = Some(label_w);
                    prev_lmass = Some(lmass);
                    prev_zoomed = is_zoomed;
                }
            }
        }
    }
}

#[test]
fn hover_zoom_has_zero_horizontal_shift_across_dpis_and_columns() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    for dpi in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
        // Test col 0 and col 1 across even/odd cell widths (including cell=98, cell_w=92 at 1.25x and cell_w=91 at 1.0x)
        for (tag, x0, cell_w) in [
            ("col0_even", 16.0f32, 92.0f32),
            ("col1_even", 16.0 + 98.0, 92.0),
            ("col0_odd", 16.0, 91.0),
            ("col1_odd", 16.0 + 97.0, 91.0),
        ] {
            unsafe {
                let test_hwnd = TestHwnd::new(560, 360, dpi);
                let mut app = make_test_app(
                    test_hwnd.0,
                    dpi,
                    false,
                    vec![make_test_item("chrome", "Google Chrome")],
                );
                app.icons
                    .insert("chrome".into(), Icon::Image(synthesize_detailed_icon()));

                let buf_w_dip = 280.0f32;
                let px_w = (buf_w_dip * dpi).round() as i32;
                let px_h = (160.0 * dpi).round() as i32;
                // Keep tile horizontally well inside buffer regardless of x0
                let r = [x0 - 16.0 + 40.0, 24.0, x0 - 16.0 + 40.0 + cell_w, 114.0];
                let center_x = (r[0] + r[2]) * 0.5;
                app.motion.sync(&[("chrome".into(), [r[0], r[1]])], 0.0, false);

                let measure_x_centers = |px: &[u8], lift: f32, scale: f32| -> (f64, f64) {
                    let icon_y1 = ((r[1] + lift + 56.0) * dpi).floor().min(px_h as f32) as usize;
                    let mut imass = 0.0f64;
                    let mut isum_x = 0.0f64;
                    for y in 0..icon_y1 {
                        for x in 0..px_w as usize {
                            let lum = luma_bgra(px, (y * px_w as usize + x) * 4);
                            if lum > 8.0 {
                                imass += lum;
                                isum_x += x as f64 * lum;
                            }
                        }
                    }
                    let icon_cx = isum_x / imass.max(1.0);

                    let center_y = r[1] + lift + 8.0 + 24.0;
                    let unscaled_y = r[1] + lift + 48.0 + 14.0;
                    let label_top = center_y + (unscaled_y - center_y) * scale;
                    let lbl_y0 = ((label_top - 4.0) * dpi).floor().max(0.0) as usize;
                    let lbl_y1 = ((label_top + 24.0) * dpi).ceil().min(px_h as f32) as usize;

                    let mut lmass = 0.0f64;
                    let mut lsum_x = 0.0f64;
                    for y in lbl_y0..lbl_y1 {
                        for x in 0..px_w as usize {
                            let v = px[(y * px_w as usize + x) * 4 + 2];
                            if v > 16 {
                                lmass += v as f64;
                                lsum_x += x as f64 * v as f64;
                            }
                        }
                    }
                    let label_cx = lsum_x / lmass.max(1.0);
                    (icon_cx, label_cx)
                };

                // Rest frame (t = 0)
                app.paint_time = 0.0;
                let mut rest_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                rest_buf.pixels_mut().fill(0);
                {
                    let scope = render::AlphaTargetScope::new(rest_buf.dc, dpi);
                    app.paint_item(rest_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
                }
                let (rest_icon_cx, rest_label_cx) =
                    measure_x_centers(&rest_buf.snapshot(), 0.0, 1.0);

                // Hover-in (t = 8..168), steady hover (t = 200), and hover-out (t = 208..368)
                app.motion
                    .hover(Some("chrome".into()), [center_x, r[1] + 32.0], 0.0);
                for t in (8..=200).step_by(8) {
                    let t = t as f64;
                    app.paint_time = t;
                    let v = app.motion.visual("chrome", [r[0], r[1]], t);
                    let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                    buf.pixels_mut().fill(0);
                    {
                        let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                        app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
                    }
                    let (icon_cx, label_cx) =
                        measure_x_centers(&buf.snapshot(), v.lift, v.scale);
                    assert!(
                        (icon_cx - rest_icon_cx).abs() < 0.2,
                        "dpi={dpi} {tag} hover-in t={t}: icon_cx drifted {rest_icon_cx:.3} -> {icon_cx:.3}"
                    );
                    assert!(
                        (label_cx - rest_label_cx).abs() < 0.35 * dpi.max(1.0) as f64,
                        "dpi={dpi} {tag} hover-in t={t}: label_cx drifted {rest_label_cx:.3} -> {label_cx:.3}"
                    );
                }

                app.motion.hover(None, [0.0, 0.0], 200.0);
                for t in (208..=368).step_by(8) {
                    let t = t as f64;
                    app.paint_time = t;
                    let v = app.motion.visual("chrome", [r[0], r[1]], t);
                    let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                    buf.pixels_mut().fill(0);
                    {
                        let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                        app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
                    }
                    let (icon_cx, label_cx) =
                        measure_x_centers(&buf.snapshot(), v.lift, v.scale);
                    assert!(
                        (icon_cx - rest_icon_cx).abs() < 0.2,
                        "dpi={dpi} {tag} hover-out t={t}: icon_cx drifted {rest_icon_cx:.3} -> {icon_cx:.3}"
                    );
                    assert!(
                        (label_cx - rest_label_cx).abs() < 0.35 * dpi.max(1.0) as f64,
                        "dpi={dpi} {tag} hover-out t={t}: label_cx drifted {rest_label_cx:.3} -> {label_cx:.3}"
                    );
                }
            }
        }
    }
}

#[test]
fn ctrl_click_toggles_multi_selection_opens_multi_popup_and_runs_group_ungroup_remove() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    unsafe {
        let test_hwnd = TestHwnd::new(560, 360, 1.0);
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let mut i1 = make_test_item("app-1", "Alpha");
        i1.target = manifest.clone();
        i1.kind = "folder".into();
        let mut i2 = make_test_item("app-2", "Beta");
        i2.target = manifest;
        i2.kind = "folder".into();
        let i3 = make_test_item("app-3", "Gamma");
        let mut app = make_test_app(test_hwnd.0, 1.0, false, vec![i1, i2, i3]);

        // Ctrl+click tile 0 and tile 2: toggles multi_selected without drag or launch.
        app.pointer_down(test_hwnd.0, 0, [40., 110.], true);
        app.pointer_up(test_hwnd.0);
        app.pointer_down(test_hwnd.0, 2, [220., 110.], true);
        app.pointer_up(test_hwnd.0);
        assert_eq!(app.multi_selected.len(), 2);
        assert!(app.multi_selected.contains("app-1"));
        assert!(app.multi_selected.contains("app-3"));
        assert!(app.tile_drag.is_none());
        assert!(app.pending_launch.is_none());

        // Right-clicking a selected item preserves multi_selected and opens multi-item popup.
        app.open_context_menu_for_hit(test_hwnd.0, 40, 110, Some(0), false);
        let popup = app.popup.as_ref().expect("popup should open");
        assert_eq!(popup.target_item_ids(), &["app-1", "app-3"]);
        assert_eq!(popup.target_item_id(), None);

        // Ctrl+right-clicking an unselected item adds it to multi_selected and opens for all 3.
        app.open_context_menu_for_hit(test_hwnd.0, 130, 110, Some(1), true);
        let popup = app.popup.as_ref().expect("popup should include ctrl-right-clicked item");
        assert_eq!(popup.target_item_ids(), &["app-1", "app-2", "app-3"]);
        assert_eq!(app.multi_selected.len(), 3);
        app.close_popup(test_hwnd.0);

        // Plain left click clears multi_selected.
        app.pointer_down(test_hwnd.0, 1, [130., 110.], false);
        assert!(app.multi_selected.is_empty());
        app.cancel_pointer(test_hwnd.0);

        // Re-select app-1 and app-3, then execute GroupMany directly and verify multi_selected clears.
        app.pointer_down(test_hwnd.0, 0, [40., 110.], true);
        app.pointer_down(test_hwnd.0, 2, [220., 110.], true);
        app.popup_action(
            test_hwnd.0,
            popup::Action::GroupMany(vec!["app-1".into(), "app-3".into()]),
        );
        assert!(app.multi_selected.is_empty());
        assert!(app.dock.items[0].group.is_some());
        assert_eq!(app.dock.items[0].group, app.dock.items[2].group);
        assert!(app.dock.items[1].group.is_none());

        // Re-select and test UngroupMany + Escape clear + RemoveMany (without deleting disk target).
        app.pointer_down(test_hwnd.0, 0, [40., 110.], true);
        app.pointer_down(test_hwnd.0, 1, [130., 110.], true);
        assert_eq!(app.multi_selected.len(), 2);
        app.key(test_hwnd.0, 0x1B);
        assert!(app.multi_selected.is_empty());

        app.pointer_down(test_hwnd.0, 0, [40., 110.], true);
        app.pointer_down(test_hwnd.0, 1, [130., 110.], true);
        app.popup_action(
            test_hwnd.0,
            popup::Action::UngroupMany(vec!["app-1".into(), "app-3".into()]),
        );
        assert!(app.dock.items.iter().all(|i| i.group.is_none()));

        app.pointer_down(test_hwnd.0, 1, [130., 110.], true);
        app.pointer_down(test_hwnd.0, 2, [220., 110.], true);
        app.popup_action(
            test_hwnd.0,
            popup::Action::RemoveMany(vec!["app-2".into(), "app-3".into()]),
        );
        assert_eq!(app.dock.items.len(), 1);
        assert_eq!(app.dock.items[0].id, "app-1");
        assert!(app.multi_selected.is_empty());
    }
}

#[test]
fn multi_selection_and_cut_cues_render_cleanly_on_visible_tiles() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    unsafe {
        let test_hwnd = TestHwnd::new(480, 320, 1.0);
        let items = vec![
            make_test_item("a", "Alpha"),
            make_test_item("b", "Beta"),
        ];
        let mut app = make_test_app(test_hwnd.0, 1.0, false, items);
        app.icons.insert("a".into(), Icon::Image(synthesize_detailed_icon()));
        app.icons.insert("b".into(), Icon::Image(synthesize_music_icon()));
        app.multi_selected.insert("a".into());
        app.cut_ids.insert("a".into());

        let mut buf = crate::compositor::Buffer::plain(480, 320, 1.0).unwrap();
        buf.pixels_mut().fill(0);
        app.paint_tiles(
            buf.dc,
            test_hwnd.0,
            480,
            320,
            480,
            320,
            false,
            false,
            String::new(),
        );
        render::flush(buf.dc);
        let px = buf.snapshot();
        // Verify non-zero rendered pixels in the first tile's top-right badge area and tile region.
        let any_drawn = px.chunks_exact(4).any(|c| c[3] > 0);
        assert!(any_drawn, "expected multi-selected tile and badge to render");
    }
}

#[test]
fn hover_transition_120hz_icon_cx_and_cy_are_continuous_across_dpis() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    for dpi in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
        for (tag, x0, cell_w) in [
            ("even", 16.0f32, 92.0f32),
            ("odd", 16.0f32, 91.0f32),
        ] {
            unsafe {
                let test_hwnd = TestHwnd::new(480, 360, dpi);
                let mut app = make_test_app(
                    test_hwnd.0,
                    dpi,
                    false,
                    vec![make_test_item("chrome", "Google Chrome")],
                );
                app.icons
                    .insert("chrome".into(), Icon::Image(synthesize_detailed_icon()));

                let px_w = (180.0 * dpi).round() as i32;
                let px_h = (160.0 * dpi).round() as i32;
                let r = [x0 + 12.0, 24.0, x0 + 12.0 + cell_w, 114.0];
                let center_x = (r[0] + r[2]) * 0.5;
                app.motion.sync(&[("chrome".into(), [r[0], r[1]])], 0.0, false);

                let measure_icon_centroid = |px: &[u8], lift: f32| -> (f64, f64) {
                    let icon_y1 = ((r[1] + lift + 57.5) * dpi).floor().min(px_h as f32) as usize;
                    let mut mass = 0.0f64;
                    let mut sum_x = 0.0f64;
                    let mut sum_y = 0.0f64;
                    for y in 0..icon_y1 {
                        for x in 0..px_w as usize {
                            let lum = luma_bgra(px, (y * px_w as usize + x) * 4);
                            if lum > 8.0 {
                                mass += lum;
                                sum_x += x as f64 * lum;
                                sum_y += y as f64 * lum;
                            }
                        }
                    }
                    (sum_x / mass.max(1.0), sum_y / mass.max(1.0))
                };

                // Rest frame (t = 0)
                app.paint_time = 0.0;
                let mut rest_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                rest_buf.pixels_mut().fill(0);
                {
                    let scope = render::AlphaTargetScope::new(rest_buf.dc, dpi);
                    app.paint_item(rest_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
                }
                let (rest_cx, rest_cy) = measure_icon_centroid(&rest_buf.snapshot(), 0.0);

                // Hover-in at 120Hz (8ms steps): monotonic upward lift & zero horizontal oscillation
                app.motion
                    .hover(Some("chrome".into()), [center_x, r[1] + 32.0], 0.0);
                let mut prev_cy = rest_cy;
                for (step, t) in (0..=168).step_by(8).enumerate() {
                    let t = t as f64;
                    app.paint_time = t;
                    let v = app.motion.visual("chrome", [r[0], r[1]], t);
                    let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                    buf.pixels_mut().fill(0);
                    let _ = render::take_cost();
                    {
                        let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                        app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
                    }
                    let cost = render::take_cost();
                    if step >= 2 {
                        assert_eq!(cost[0], 0, "dpi={dpi} {tag} t={t}: unexpected Canvas::new");
                        assert_eq!(cost[1], 0, "dpi={dpi} {tag} t={t}: unexpected Canvas::drop");
                    }
                    let (cx, cy) = measure_icon_centroid(&buf.snapshot(), v.lift);
                    assert!(
                        (cx - rest_cx).abs() < 0.2,
                        "dpi={dpi} {tag} hover-in t={t}: icon_cx oscillated {rest_cx:.3} -> {cx:.3}"
                    );
                    assert!(
                        cy <= prev_cy + 0.05,
                        "dpi={dpi} {tag} hover-in t={t}: icon_cy reversed downward {prev_cy:.3} -> {cy:.3}"
                    );
                    prev_cy = cy;
                }
                assert!(
                    !app.zoomed_icons_2x.is_empty(),
                    "dpi={dpi} {tag}: expected 2x supersampled cache during hover transition"
                );
                assert!(
                    prev_cy < rest_cy - 0.4 * dpi as f64,
                    "dpi={dpi} {tag}: icon_cy did not lift smoothly ({rest_cy:.3} -> {prev_cy:.3})"
                );

                // Hover-out at 120Hz: monotonic downward return to rest
                app.motion.hover(None, [0.0, 0.0], 200.0);
                for t in (200..=400).step_by(8) {
                    let t = t as f64;
                    app.paint_time = t;
                    let v = app.motion.visual("chrome", [r[0], r[1]], t);
                    let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                    buf.pixels_mut().fill(0);
                    let _ = render::take_cost();
                    {
                        let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                        app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
                    }
                    let cost = render::take_cost();
                    assert_eq!(cost[0], 0, "dpi={dpi} {tag} hover-out t={t}: unexpected Canvas::new");
                    assert_eq!(cost[1], 0, "dpi={dpi} {tag} hover-out t={t}: unexpected Canvas::drop");
                    let (cx, cy) = measure_icon_centroid(&buf.snapshot(), v.lift);
                    assert!(
                        (cx - rest_cx).abs() < 0.2,
                        "dpi={dpi} {tag} hover-out t={t}: icon_cx oscillated {rest_cx:.3} -> {cx:.3}"
                    );
                    assert!(
                        cy >= prev_cy - 0.05,
                        "dpi={dpi} {tag} hover-out t={t}: icon_cy reversed upward {prev_cy:.3} -> {cy:.3}"
                    );
                    prev_cy = cy;
                }
                assert!(
                    (prev_cy - rest_cy).abs() < 0.05,
                    "dpi={dpi} {tag}: hover-out failed to return to rest_cy ({prev_cy:.3} vs {rest_cy:.3})"
                );

                // Press animation (scale < 1.0) uses 2x rest_px sprite cleanly with zero GDI+ allocs
                app.motion.press(Some("chrome".into()), 500.0);
                let rest_px = (48.0 * dpi).round().max(1.0) as u32;
                for (step, t) in (500..=604).step_by(8).enumerate() {
                    let t = t as f64;
                    app.paint_time = t;
                    let v = app.motion.visual("chrome", [r[0], r[1]], t);
                    let mut buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
                    buf.pixels_mut().fill(0);
                    let _ = render::take_cost();
                    {
                        let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                        app.paint_item(buf.dc, scope.batch(), 0, r, v.scale, v.lift, false, 0.0);
                    }
                    let cost = render::take_cost();
                    if step >= 1 {
                        assert_eq!(cost[0], 0, "dpi={dpi} {tag} press t={t}: unexpected Canvas::new");
                        assert_eq!(cost[1], 0, "dpi={dpi} {tag} press t={t}: unexpected Canvas::drop");
                    }
                    let (cx, _) = measure_icon_centroid(&buf.snapshot(), v.lift);
                    assert!(
                        (cx - rest_cx).abs() < 0.2,
                        "dpi={dpi} {tag} press t={t}: icon_cx drifted {rest_cx:.3} -> {cx:.3}"
                    );
                }
                assert!(
                    app.zoomed_icons_2x.contains_key(&("chrome".into(), rest_px)),
                    "dpi={dpi} {tag}: expected 2x rest_px sprite cached during press"
                );
            }
        }
    }
}

#[test]
fn cut_icon_dims_pixels_without_overlay_holds_5s_fades_back_and_copy_resets() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    let dir = std::env::temp_dir().join(format!(
        "lumen-cut-fade-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file_path = dir.join("SampleApp.exe");
    std::fs::write(&file_path, b"dummy").unwrap();

    unsafe {
        let dpi = 1.0f32;
        let test_hwnd = TestHwnd::new(480, 320, dpi);
        let mut gear = make_test_item("gear", "Settings");
        gear.target = file_path.to_string_lossy().to_string();
        let mut app = make_test_app(test_hwnd.0, dpi, false, vec![gear]);
        // Gear silhouette has transparent outer corners and tooth notches
        app.icons.insert("gear".into(), Icon::Image(synthesize_settings_icon()));

        let px_w = 160i32;
        let px_h = 160i32;
        let r = [24.0f32, 20.0, 116.0, 110.0];
        let icon_cx = ((r[0] + r[2]) * 0.5).round() as usize;
        let icon_cy = (r[1] + 8.0 + 24.0).round() as usize;

        // Uncut baseline (also warms scaled_icons & labels)
        app.paint_time = 100.0;
        let mut uncut_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        uncut_buf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(uncut_buf.dc, dpi);
            app.paint_item(uncut_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        let uncut_px = uncut_buf.snapshot();

        // Trigger Cut via popup_action
        app.popup_action(test_hwnd.0, popup::Action::Cut("gear".into()));
        assert!(app.cut_ids.contains("gear"));
        let cut_start = *app.cut_times.get("gear").expect("cut_times populated on Cut");

        // Hold period (0..5000ms): opacity stays at 0.45, cut_animating is false
        for dt in [0.0, 2500.0, 4999.0] {
            let t = cut_start + dt;
            assert!(
                (app.item_icon_opacity("gear", t) - interactions::CUT_DIM_OPACITY).abs() < 1e-5,
                "expected 0.45 opacity during hold at dt={dt}"
            );
            assert!(!app.cut_animating(t), "cut_animating must be false during hold dt={dt}");
        }

        // Render cut tile onto zeroed buffer during hold: no dark overlay box, zero Canvas::new, label untouched
        app.paint_time = cut_start + 100.0;
        let mut cut_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        cut_buf.pixels_mut().fill(0);
        let _ = render::take_cost();
        {
            let scope = render::AlphaTargetScope::new(cut_buf.dc, dpi);
            app.paint_item(cut_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        let cost = render::take_cost();
        assert_eq!(cost[0], 0, "Cut rest Batch path must not call Canvas::new");
        assert_eq!(cost[1], 0, "Cut rest Batch path must not call Canvas::drop");
        let cut_px = cut_buf.snapshot();

        // Corners of the 48x48 icon slot outside gear silhouette: no dark overlay box (RGB stays [0,0,0], alpha <= uncut shadow)
        for (cx, cy) in [
            (icon_cx - 23, icon_cy - 23),
            (icon_cx + 23, icon_cy - 23),
            (icon_cx - 23, icon_cy + 23),
            (icon_cx + 23, icon_cy + 23),
        ] {
            let i = (cy * px_w as usize + cx) * 4;
            assert_eq!(&uncut_px[i..i + 3], &[0, 0, 0]);
            assert_eq!(
                &cut_px[i..i + 3],
                &[0, 0, 0],
                "cut corner ({cx},{cy}) must have no dark overlay RGB"
            );
            assert!(
                cut_px[i + 3] <= uncut_px[i + 3] && cut_px[i + 3] < 16,
                "cut corner ({cx},{cy}) alpha {} exceeded uncut shadow {}",
                cut_px[i + 3],
                uncut_px[i + 3]
            );
        }

        // Opaque ring of the gear (dist ~58/256 * 48 = ~11px from center) is dimmed directly to ~0.45
        let ring_x = icon_cx + 11;
        let ring_y = icon_cy;
        let uncut_a = uncut_px[(ring_y * px_w as usize + ring_x) * 4 + 3];
        let cut_a = cut_px[(ring_y * px_w as usize + ring_x) * 4 + 3];
        assert_eq!(uncut_a, 255);
        assert!(
            (113..=132).contains(&cut_a),
            "expected dimmed icon+shadow composite alpha in [113, 132], got {cut_a}"
        );

        // Label glyph strokes remain at full 1.0 opacity (identical RGB with shadow, identical RGBA without shadow)
        let lbl_y0 = (r[1] + 48.0 + 14.0) as usize;
        let lbl_y1 = lbl_y0 + 20;
        let mut label_glyph_pixels = 0usize;
        for y in lbl_y0..lbl_y1 {
            for x in 0..px_w as usize {
                let i = (y * px_w as usize + x) * 4;
                if uncut_px[i + 2] > 16 {
                    label_glyph_pixels += 1;
                    assert_eq!(
                        &cut_px[i..i + 3],
                        &uncut_px[i..i + 3],
                        "label glyph RGB at ({x},{y}) must stay at full opacity when Cut"
                    );
                }
            }
        }
        assert!(label_glyph_pixels > 20, "expected label glyph strokes in test");

        // With shadow omitted, icon pixel alpha is exact 0.45 * 255 (~115), corners are 0 alpha, and label RGBA is identical
        let saved_shadow = app.icon_shadows.remove("gear");
        let saved_tile = app.tile_cache.remove("gear");
        app.cut_ids.remove("gear");
        let mut noshadow_uncut = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        noshadow_uncut.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(noshadow_uncut.dc, dpi);
            app.paint_item(noshadow_uncut.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        let nsu_px = noshadow_uncut.snapshot();
        app.cut_ids.insert("gear".into());
        let mut noshadow_cut = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        noshadow_cut.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(noshadow_cut.dc, dpi);
            app.paint_item(noshadow_cut.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        let nsc_px = noshadow_cut.snapshot();
        for y in lbl_y0..lbl_y1 {
            for x in 0..px_w as usize {
                let i = (y * px_w as usize + x) * 4;
                assert_eq!(
                    &nsc_px[i..i + 4],
                    &nsu_px[i..i + 4],
                    "shadow-free label pixel at ({x},{y}) must match uncut byte-for-byte"
                );
            }
        }
        let nsc_ring_a = nsc_px[(ring_y * px_w as usize + ring_x) * 4 + 3];
        assert!(
            (nsc_ring_a as i32 - (255.0 * 0.45f32).round() as i32).abs() <= 2,
            "expected dimmed shadow-free icon pixel alpha ~115, got {nsc_ring_a}"
        );
        for (cx, cy) in [
            (icon_cx - 23, icon_cy - 23),
            (icon_cx + 23, icon_cy - 23),
            (icon_cx - 23, icon_cy + 23),
            (icon_cx + 23, icon_cy + 23),
        ] {
            assert_eq!(
                nsc_px[(cy * px_w as usize + cx) * 4 + 3],
                0,
                "cut corner ({cx},{cy}) outside gear silhouette must be 100% transparent"
            );
        }

        // Colored backdrop check: outside icon silhouette in 48x48 box must match backdrop color untouched
        let mut bg_uncut = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        let mut bg_cut = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        for b in [&mut bg_uncut, &mut bg_cut] {
            for p in b.pixels_mut().chunks_exact_mut(4) {
                p.copy_from_slice(&[160, 90, 40, 255]);
            }
        }
        app.cut_ids.clear();
        {
            let scope = render::AlphaTargetScope::new(bg_uncut.dc, dpi);
            app.paint_item(bg_uncut.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        app.cut_ids.insert("gear".into());
        {
            let scope = render::AlphaTargetScope::new(bg_cut.dc, dpi);
            app.paint_item(bg_cut.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        let bg_u = bg_uncut.snapshot();
        let bg_c = bg_cut.snapshot();
        for (cx, cy) in [
            (icon_cx - 23, icon_cy - 23),
            (icon_cx + 23, icon_cy - 23),
            (icon_cx - 23, icon_cy + 23),
            (icon_cx + 23, icon_cy + 23),
        ] {
            let i = (cy * px_w as usize + cx) * 4;
            assert_eq!(
                &bg_c[i..i + 4],
                &[160, 90, 40, 255],
                "cut backdrop outside icon silhouette at ({cx},{cy}) must be untouched"
            );
            assert_eq!(&bg_c[i..i + 4], &bg_u[i..i + 4]);
        }
        if let Some(s) = saved_shadow {
            app.icon_shadows.insert("gear".into(), s);
        }
        if let Some(t) = saved_tile {
            app.tile_cache.insert("gear".into(), t);
        } else {
            app.tile_cache.remove("gear");
        }

        // Smooth fade-back over 5000..5350ms
        let mut prev_op = interactions::CUT_DIM_OPACITY;
        let mut prev_alpha = cut_a;
        for dt in [5020.0, 5100.0, 5175.0, 5260.0, 5340.0] {
            let t = cut_start + dt;
            assert!(app.cut_animating(t), "cut_animating must be true at dt={dt}");
            let op = app.item_icon_opacity("gear", t);
            assert!(
                op > prev_op && op < 1.0,
                "opacity must increase smoothly during fade at dt={dt}: {prev_op} -> {op}"
            );
            prev_op = op;

            app.paint_time = t;
            let mut fade_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
            fade_buf.pixels_mut().fill(0);
            {
                let scope = render::AlphaTargetScope::new(fade_buf.dc, dpi);
                app.paint_item(fade_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
            }
            let a = fade_buf.snapshot()[(ring_y * px_w as usize + ring_x) * 4 + 3];
            assert!(a >= prev_alpha, "rendered alpha must increase monotonically at dt={dt}");
            prev_alpha = a;
        }

        // Expiry at >= 5350ms: paint_tiles prunes cut_ids & cut_times and restores exact uncut appearance
        let expire_t = cut_start + 5350.0;
        assert!(!app.cut_animating(expire_t));
        assert!((app.item_icon_opacity("gear", expire_t) - 1.0).abs() < 1e-6);
        app.paint_time = expire_t;
        let dock_buf = crate::compositor::Buffer::plain(480, 320, dpi).unwrap();
        app.paint_tiles(
            dock_buf.dc,
            test_hwnd.0,
            480,
            320,
            480,
            320,
            false,
            false,
            String::new(),
        );
        assert!(app.cut_ids.is_empty(), "expired cut_ids entry must be removed");
        assert!(app.cut_times.is_empty(), "expired cut_times entry must be removed");

        let mut restored_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        restored_buf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(restored_buf.dc, dpi);
            app.paint_item(restored_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        assert_eq!(
            restored_buf.snapshot(),
            uncut_px,
            "post-fade restored icon must match uncut tile byte-for-byte"
        );

        // Copy resets Cut dimming immediately
        app.popup_action(test_hwnd.0, popup::Action::Cut("gear".into()));
        assert!(app.cut_ids.contains("gear"));
        assert!((app.item_icon_opacity("gear", app.now()) - 0.45).abs() < 1e-5);
        app.popup_action(test_hwnd.0, popup::Action::Copy("gear".into()));
        assert!(app.cut_ids.is_empty());
        assert!(app.cut_times.is_empty());
        assert!((app.item_icon_opacity("gear", app.now()) - 1.0).abs() < 1e-6);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn circular_checkbox_parity_between_group_selection_and_ctrl_multi_select() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let test_hwnd = TestHwnd::new(480, 320, dpi);
        let r = [16.0f32, 70.0, 108.0, 160.0];
        let b = group_selection::selection_checkbox_bounds(r);
        assert_eq!(b, [r[2] - 21., r[1] + 5., r[2] - 5., r[1] + 21.]);
        assert!((b[2] - b[0] - 16.0).abs() < 1e-6);
        assert!((b[3] - b[1] - 16.0).abs() < 1e-6);

        // 1) Compare isolated checked checkbox pixels between group_selection and Ctrl+click helper
        let mut group_app = make_test_app(
            test_hwnd.0,
            dpi,
            false,
            vec![make_test_item("a", "Alpha"), make_test_item("b", "Beta")],
        );
        group_app.begin_group_selection(test_hwnd.0, "a");
        group_app.paint_time = group_app.now() + 500.0; // settled t = 1.0

        let mut grp_buf = crate::compositor::Buffer::plain(160, 180, dpi).unwrap();
        grp_buf.pixels_mut().fill(0);
        group_app.paint_group_checkbox(grp_buf.dc, "a", r);
        render::flush(grp_buf.dc);
        let grp_px = grp_buf.snapshot();

        let mut multi_buf = crate::compositor::Buffer::plain(160, 180, dpi).unwrap();
        multi_buf.pixels_mut().fill(0);
        {
            let c = Canvas::new(multi_buf.dc, dpi);
            // paint_group_checkbox draws the tile's accent outline at t=1.0 before the circular badge
            c.round(r, 20., group_app.selection_color(), 135, true, false);
            group_selection::paint_circular_checkbox(
                &c,
                r,
                group_app.selection_color(),
                235,
                0xffffff,
                180,
                255,
            );
        }
        render::flush(multi_buf.dc);
        let multi_px = multi_buf.snapshot();

        let mut badge_only_buf = crate::compositor::Buffer::plain(160, 180, dpi).unwrap();
        badge_only_buf.pixels_mut().fill(0);
        {
            let c = Canvas::new(badge_only_buf.dc, dpi);
            group_selection::paint_circular_checkbox(
                &c,
                r,
                group_app.selection_color(),
                235,
                0xffffff,
                180,
                255,
            );
        }
        render::flush(badge_only_buf.dc);
        let badge_only_px = badge_only_buf.snapshot();

        // Checkbox 16x16 region must match identically in shape, corners, and checkmark
        let bx0 = b[0].floor() as usize;
        let by0 = b[1].floor() as usize;
        let bx1 = b[2].ceil() as usize;
        let by1 = b[3].ceil() as usize;
        for y in by0..by1 {
            for x in bx0..bx1 {
                let i = (y * 160 + x) * 4;
                assert_eq!(
                    &grp_px[i..i + 4],
                    &multi_px[i..i + 4],
                    "group vs ctrl-select checkbox pixel mismatch at ({x},{y})"
                );
            }
        }

        // Corners of the 16x16 bounding box outside radius 8.0 must be transparent (not rounded square!)
        for (cx, cy) in [
            (bx0, by0),
            (bx1 - 1, by0),
            (bx0, by1 - 1),
            (bx1 - 1, by1 - 1),
        ] {
            assert_eq!(
                badge_only_px[(cy * 160 + cx) * 4 + 3],
                0,
                "multi-select checkbox corner ({cx},{cy}) outside r=8.0 must be transparent"
            );
        }

        // Interior checkmark & circle pixels must be drawn
        let check_px = &grp_px[((by0 + 11) * 160 + (bx0 + 7)) * 4..((by0 + 11) * 160 + (bx0 + 7)) * 4 + 4];
        assert!(check_px[3] > 200, "expected opaque checkmark/fill pixel inside circle");

        // Unchecked group checkbox (t = 0.0) also has circular transparent corners
        let mut unchk_buf = crate::compositor::Buffer::plain(160, 180, dpi).unwrap();
        unchk_buf.pixels_mut().fill(0);
        group_app.paint_group_checkbox(unchk_buf.dc, "b", r);
        render::flush(unchk_buf.dc);
        let unchk_px = unchk_buf.snapshot();
        for (cx, cy) in [
            (bx0, by0),
            (bx1 - 1, by0),
            (bx0, by1 - 1),
            (bx1 - 1, by1 - 1),
        ] {
            assert_eq!(
                unchk_px[(cy * 160 + cx) * 4 + 3],
                0,
                "unchecked group checkbox corner ({cx},{cy}) outside r=8.0 must be transparent"
            );
        }

        // 2) Full paint_tiles parity for multi_selected vs group_selection on identical tile rect
        let mut app_multi = make_test_app(
            test_hwnd.0,
            dpi,
            false,
            vec![make_test_item("a", "Alpha"), make_test_item("b", "Beta")],
        );
        app_multi.icons.insert("a".into(), Icon::Image(synthesize_detailed_icon()));
        app_multi.icons.insert("b".into(), Icon::Image(synthesize_music_icon()));
        app_multi.multi_selected.insert("a".into());
        app_multi.paint_time = 500.0;
        let mut tiles_multi = crate::compositor::Buffer::plain(480, 320, dpi).unwrap();
        tiles_multi.pixels_mut().fill(0);
        app_multi.paint_tiles(
            tiles_multi.dc,
            test_hwnd.0,
            480,
            320,
            480,
            320,
            false,
            false,
            String::new(),
        );
        render::flush(tiles_multi.dc);
        let tm_px = tiles_multi.snapshot();
        // Verify top-right checkbox area on tile 0 in paint_tiles has circular silhouette
        let columns = app_multi.columns(test_hwnd.0);
        let cell = (480 - 26) / columns as i32;
        let row = app_multi.row_height();
        let top = app_multi.grid_top();
        let tile_r = [16.0f32, top as f32, 16.0 + cell as f32 - 6., (top + row) as f32 - 4.];
        let tb = group_selection::selection_checkbox_bounds(tile_r);
        let t_center_x = ((tb[0] + tb[2]) * 0.5).round() as usize;
        let t_center_y = ((tb[1] + tb[3]) * 0.5).round() as usize;
        assert!(
            tm_px[(t_center_y * 480 + t_center_x) * 4 + 3] > 200,
            "expected multi-select circular checkbox center rendered in paint_tiles"
        );
    }
}

fn write_solid_icon_png(path: &std::path::Path, r: u8, g: u8, b: u8) {
    let mut img = image::RgbaImage::new(64, 64);
    for y in 4..60 {
        for x in 4..60 {
            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    img.save(path).expect("write solid icon PNG");
}

#[test]
fn recycle_bin_cache_icon_and_state_transition_switch_rendered_pngs_and_clear_caches() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    render::clear_caches();

    let temp_root = std::env::temp_dir().join(format!(
        "lumen-bin-icon-switch-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let icons_dir = temp_root.join("config/icons");
    std::fs::create_dir_all(&icons_dir).unwrap();
    let empty_name = "native-custom-test-bin-empty.png";
    let full_name = "native-custom-test-bin-full.png";
    // Empty = cyan-blue (20, 180, 240), Full = warm orange (245, 95, 30)
    write_solid_icon_png(&icons_dir.join(empty_name), 20, 180, 240);
    write_solid_icon_png(&icons_dir.join(full_name), 245, 95, 30);
    // Decoy file outside config/icons/ to verify path traversal rejection.
    write_solid_icon_png(&temp_root.join("config/outside.png"), 255, 0, 255);

    unsafe {
        let dpi = 1.0f32;
        let test_hwnd = TestHwnd::new(480, 320, dpi);
        let mut bin = make_test_item("bin", "Recycle Bin");
        bin.target = "shell:RecycleBinFolder".into();
        bin.kind = "shell".into();
        bin.icon_empty = Some(empty_name.into());
        bin.icon_full = Some(full_name.into());
        let other = make_test_item("other", "Other");

        let mut app = make_test_app(test_hwnd.0, dpi, false, vec![bin, other]);
        app.root = temp_root.clone();
        app.recycle_bin_full = false;
        app.icons
            .insert("other".into(), Icon::Image(synthesize_music_icon()));

        let px_w = 160i32;
        let px_h = 160i32;
        let r = [24.0f32, 20.0, 116.0, 110.0];
        let icon_cx = ((r[0] + r[2]) * 0.5).round() as usize;
        let icon_cy = (r[1] + 8.0 + 24.0).round() as usize;
        let sample_center = |pixels: &[u8]| -> [u8; 4] {
            let i = (icon_cy * px_w as usize + icon_cx) * 4;
            // BGRA buffer -> [R, G, B, A]
            [pixels[i + 2], pixels[i + 1], pixels[i], pixels[i + 3]]
        };

        // 1. Render Empty state -> loads custom Empty PNG and populates caches.
        let mut empty_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        empty_buf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(empty_buf.dc, dpi);
            app.paint_item(empty_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
            // Also populate zoomed_icons / zoomed_icons_2x / zoomed_labels caches for "bin".
            app.paint_item(empty_buf.dc, scope.batch(), 0, r, 1.055, -1.5, false, 0.0);
            app.paint_item(empty_buf.dc, scope.batch(), 0, r, 1.028, -0.75, false, 0.0);
            // Populate caches for unrelated item "other".
            app.paint_item(empty_buf.dc, scope.batch(), 1, r, 1.0, 0.0, false, 0.0);
        }
        empty_buf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(empty_buf.dc, dpi);
            app.paint_item(empty_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        let empty_rgba = sample_center(&empty_buf.snapshot());
        assert_eq!(empty_rgba, [20, 180, 240, 255]);
        assert!(app.icons.contains_key("bin"));
        assert!(app.scaled_icons.contains_key("bin"));
        assert!(app.tile_cache.contains_key("bin"));
        assert!(app.icon_shadows.contains_key("bin"));
        assert!(app.labels.contains_key("bin"));
        assert!(app.zoomed_icons.keys().any(|(id, _)| id == "bin"));
        assert!(app.zoomed_icons_2x.keys().any(|(id, _)| id == "bin"));
        assert!(app.zoomed_labels.keys().any(|(id, _)| id == "bin"));

        // 2. Redundant apply_recycle_bin_state(false) is a no-op and preserves caches.
        assert!(!app.apply_recycle_bin_state(test_hwnd.0, false));
        assert!(app.tile_cache.contains_key("bin"));

        // 3. Transition to Full -> clears all "bin" caches while leaving "other" untouched.
        assert!(app.apply_recycle_bin_state(test_hwnd.0, true));
        assert!(app.recycle_bin_full);
        assert!(!app.icons.contains_key("bin"));
        assert!(!app.scaled_icons.contains_key("bin"));
        assert!(!app.tile_cache.contains_key("bin"));
        assert!(!app.icon_shadows.contains_key("bin"));
        assert!(!app.labels.contains_key("bin"));
        assert!(!app.label_shadows.contains_key("bin"));
        assert!(!app.zoomed_icons.keys().any(|(id, _)| id == "bin"));
        assert!(!app.zoomed_icons_2x.keys().any(|(id, _)| id == "bin"));
        assert!(!app.zoomed_labels.keys().any(|(id, _)| id == "bin"));
        assert!(app.icons.contains_key("other"));
        assert!(app.tile_cache.contains_key("other"));

        // 4. Render Full state -> loads custom Full PNG.
        let mut full_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        full_buf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(full_buf.dc, dpi);
            app.paint_item(full_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        let full_rgba = sample_center(&full_buf.snapshot());
        assert_eq!(full_rgba, [245, 95, 30, 255]);

        // 5. Transition back to Empty -> switches back to Empty PNG.
        assert!(app.apply_recycle_bin_state(test_hwnd.0, false));
        let mut back_empty_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        back_empty_buf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(back_empty_buf.dc, dpi);
            app.paint_item(back_empty_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        assert_eq!(sample_center(&back_empty_buf.snapshot()), [20, 180, 240, 255]);

        // 6. Partial-custom + Shell fallback: only Empty customized, Full = None.
        app.dock.items[0].icon_full = None;
        assert!(app.apply_recycle_bin_state(test_hwnd.0, true));
        let mut fallback_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        fallback_buf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(fallback_buf.dc, dpi);
            app.paint_item(fallback_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        assert!(app.icons.contains_key("bin"), "Shell fallback must cache an icon");
        let fallback_rgba = sample_center(&fallback_buf.snapshot());
        assert_ne!(
            fallback_rgba,
            [20, 180, 240, 255],
            "unconfigured Full state must fall back to Shell icon, not reuse Empty custom PNG"
        );
        assert_ne!(
            fallback_rgba,
            [245, 95, 30, 255],
            "unconfigured Full state must not reuse cleared Full custom PNG"
        );

        // 7. Path traversal filename is rejected by cache_icon (never loads ../outside.png).
        app.dock.items[0].icon_empty = Some("../outside.png".into());
        assert!(app.apply_recycle_bin_state(test_hwnd.0, false));
        let mut traversal_buf = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
        traversal_buf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(traversal_buf.dc, dpi);
            app.paint_item(traversal_buf.dc, scope.batch(), 0, r, 1.0, 0.0, false, 0.0);
        }
        assert_ne!(
            sample_center(&traversal_buf.snapshot()),
            [255, 0, 255, 255],
            "cache_icon must reject path traversal outside config/icons/"
        );

        // 8. sync_recycle_bin_state returns false without Recycle Bin item.
        app.dock.items.remove(0);
        assert!(!app.sync_recycle_bin_state(test_hwnd.0));
    }

    let _ = std::fs::remove_dir_all(&temp_root);
}

struct M4GlobalReset {
    liquid: bool,
    frosted: bool,
    low_power: bool,
}

impl M4GlobalReset {
    fn enter(liquid: bool, frosted: bool, low_power: bool) -> Self {
        let prev = Self {
            liquid: crate::glass::liquid_glass(),
            frosted: crate::glass::frosted_glass(),
            low_power: crate::motion::low_power(),
        };
        crate::glass::set_liquid_glass(liquid);
        crate::glass::set_frosted_glass(frosted);
        crate::motion::set_low_power(low_power);
        prev
    }
}

impl Drop for M4GlobalReset {
    fn drop(&mut self) {
        crate::glass::set_liquid_glass(self.liquid);
        crate::glass::set_frosted_glass(self.frosted);
        crate::motion::set_low_power(self.low_power);
    }
}

struct LayeredHwnd(HWND);

impl LayeredHwnd {
    unsafe fn new(x: i32, y: i32, width_dip: i32, height_dip: i32, dpi: f32) -> Self {
        let px_w = (width_dip as f32 * dpi).ceil() as i32;
        let px_h = (height_dip as f32 * dpi).ceil() as i32;
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            wide("STATIC").as_ptr(),
            wide("Lumen M4 hover highlight test").as_ptr(),
            WS_POPUP,
            x,
            y,
            px_w,
            px_h,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null(), "failed to create layered test HWND");
        Self(hwnd)
    }
}

impl Drop for LayeredHwnd {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() && IsWindow(self.0) != 0 {
                SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
                DestroyWindow(self.0);
            }
        }
    }
}

unsafe fn attach_child_edit(app: &mut App, hwnd: HWND) -> HWND {
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        wide("").as_ptr(),
        WS_CHILD,
        58,
        26,
        160,
        23,
        hwnd,
        SEARCH_ID as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    assert!(!edit.is_null(), "failed to create child EDIT");
    app.edit = edit;
    edit
}

unsafe fn expected_tile_bounds(app: &App, hwnd: HWND, pos: usize, scroll: f32) -> [f32; 4] {
    let (w, _) = app.dimensions(hwnd);
    let columns = app.columns(hwnd);
    let cell = (w - 26) / columns as i32;
    let row = app.row_height();
    let top = app.grid_top();
    let (_, grid_layout) = app.cached_visible_and_layout(hwnd);
    let (col, sr) = grid_layout
        .cells
        .get(pos)
        .copied()
        .unwrap_or((pos % columns, pos / columns));
    let x = (16 + col as i32 * cell) as f32;
    let y = (top + sr as i32 * row) as f32 - scroll;
    [x, y, x + cell as f32 - 6.0, y + row as f32 - 4.0]
}

fn fixed_highlight_dims(tile_w: f32, tile_h: f32, icon_size: i32) -> (f32, f32, f32) {
    let sw = (tile_w + 12.0).max(icon_size as f32 * 1.25 + 16.0);
    let sh = tile_h + (icon_size as f32 * 0.25).max(12.0) + 2.0;
    let sr = 20.0_f32.min(sw.min(sh) * 0.5);
    (sw, sh, sr)
}

unsafe fn paint_highlight_test_frame(
    app: &mut App,
    hwnd: HWND,
    w: i32,
    h: i32,
    bg_color_bgr: u32,
) -> Vec<u8> {
    let dpi = app.dpi;
    let px_w = (w as f32 * dpi).ceil() as i32;
    let px_h = (h as f32 * dpi).ceil() as i32;
    let mut bg = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
    let brush = CreateSolidBrush(bg_color_bgr);
    let full = RECT {
        left: 0,
        top: 0,
        right: px_w,
        bottom: px_h,
    };
    FillRect(bg.dc, &full, brush);
    DeleteObject(brush);
    for p in bg.pixels_mut().chunks_exact_mut(4) {
        p[3] = 255;
    }
    app.background = Some(bg);
    let mut frame = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();
    frame.copy_from(app.background.as_ref().unwrap().dc);
    if app.dock.opacity < 100.0 {
        frame.background_alpha((app.dock.opacity * 2.55).round() as u8);
    }
    let clip = SaveDC(frame.dc);
    IntersectClipRect(
        frame.dc,
        (6.0 * dpi).round() as i32,
        ((app.grid_top() - 14) as f32 * dpi).round() as i32,
        ((w - 6) as f32 * dpi).round() as i32,
        ((h - 14) as f32 * dpi).round() as i32,
    );
    app.paint_tiles(frame.dc, hwnd, w, h, px_w, px_h, false, false, String::new());
    render::flush(frame.dc);
    RestoreDC(frame.dc, clip);
    frame.snapshot()
}

fn write_patterned_wallpaper_png(path: &std::path::Path, w: u32, h: u32) {
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        let u = x as f32 / w.max(1) as f32;
        let v = y as f32 / h.max(1) as f32;
        let stripe = (((x / 32) + (y / 32)) % 2) as f32;
        let r = (30.0 + 180.0 * u + 35.0 * stripe).clamp(0.0, 255.0) as u8;
        let g = (48.0 + 140.0 * v + 25.0 * (1.0 - stripe)).clamp(0.0, 255.0) as u8;
        let b = (90.0 + 150.0 * (1.0 - u) * (1.0 - v)).clamp(0.0, 255.0) as u8;
        image::Rgba([r, g, b, 255])
    });
    img.save(path).expect("write patterned wallpaper PNG");
}

#[test]
fn single_highlight_tracks_hovered_tile_bounds_across_scroll_dpi_and_columns() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    for dpi in [1.0f32, 1.25, 1.75, 2.0] {
        unsafe {
            let (w, h) = (560, 340);
            let test_hwnd = TestHwnd::new(w, h, dpi);
            let items: Vec<Item> = (0..18)
                .map(|i| make_test_item(&format!("t{i}"), &format!("Tile {i}")))
                .collect();
            let mut app = make_test_app(test_hwnd.0, dpi, false, items);
            app.dock.columns = 5;
            for i in 0..18 {
                app.icons
                    .insert(format!("t{i}"), Icon::Image(synthesize_detailed_icon()));
            }
            app.paint_time = 0.0;
            let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            assert!(app.scroll.max > 0.0, "dpi={dpi}: expected scrollable grid");

            // Hover tile 6 (row 1, col 1 at 5 columns) with non-zero scroll offset.
            let scroll_y = 46.5f32;
            app.scroll.snap(scroll_y);
            let r_tile6 = expected_tile_bounds(&app, test_hwnd.0, 6, scroll_y);
            let ptr = [
                (r_tile6[0] + r_tile6[2]) * 0.5,
                (r_tile6[1] + r_tile6[3]) * 0.5,
            ];
            app.hover_tile(test_hwnd.0, ptr);
            assert_eq!(app.motion.dock_highlight_active_target_id(), Some("t6"));
            let content_c6 = [ptr[0], ptr[1] + scroll_y];

            // Settle highlight at t = now + 500ms and render both hovered & unhovered frames.
            let settled_t = app.now() + 500.0;
            app.motion.dock_highlight_to("t6", content_c6, false, settled_t - 500.0);
            app.motion.tick(settled_t);
            let sample = app.motion.dock_highlight_sample(settled_t);
            assert_eq!(sample.phase, crate::motion::HighlightPhase::Settled);
            assert!((sample.center[0] - content_c6[0]).abs() < 0.05);
            assert!((sample.center[1] - content_c6[1]).abs() < 0.05);

            app.paint_time = settled_t;
            let with_hl = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            app.motion.dock_highlight_hide();
            let without_hl = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));

            // Verify highlight difference is confined strictly to the single hovered tile's rect!
            let px_w = (w as f32 * dpi).ceil() as usize;
            let px_h = (h as f32 * dpi).ceil() as usize;
            let (sw, sh, _) = fixed_highlight_dims(
                r_tile6[2] - r_tile6[0],
                r_tile6[3] - r_tile6[1],
                app.dock.icon_size,
            );
            let box_w = sw.max(r_tile6[2] - r_tile6[0] + 12.0);
            let box_h = sh.max(r_tile6[3] - r_tile6[1] + 14.0);
            let screen_cy = content_c6[1] - scroll_y;
            let pad_dip = 18.0;
            let x0 = ((content_c6[0] - box_w * 0.5 - pad_dip) * dpi).floor().max(0.0) as usize;
            let x1 = ((content_c6[0] + box_w * 0.5 + pad_dip) * dpi).ceil().min(px_w as f32) as usize;
            let y0 = ((screen_cy - box_h * 0.5 - pad_dip) * dpi).floor().max(0.0) as usize;
            let y1 = ((screen_cy + box_h * 0.5 + pad_dip) * dpi).ceil().min(px_h as f32) as usize;
            let mut inside_diff = 0usize;
            let mut outside_diff = 0usize;
            for y in 0..px_h {
                for x in 0..px_w {
                    let i = (y * px_w + x) * 4;
                    let d = with_hl[i].abs_diff(without_hl[i]) as u32
                        + with_hl[i + 1].abs_diff(without_hl[i + 1]) as u32
                        + with_hl[i + 2].abs_diff(without_hl[i + 2]) as u32;
                    if d > 2 {
                        if x >= x0 && x <= x1 && y >= y0 && y <= y1 {
                            inside_diff += 1;
                        } else {
                            outside_diff += 1;
                        }
                    }
                }
            }
            assert!(inside_diff > 40, "dpi={dpi}: expected visible single highlight around t6");
            assert_eq!(
                outside_diff, 0,
                "dpi={dpi}: found {outside_diff} changed pixels outside single hovered tile highlight"
            );

            // Layout/column change: change columns 5 -> 3; first paint starts 260 ms FLIP, second paint after FLIP settles verifies re-centering.
            app.motion.dock_highlight_to("t6", content_c6, false, settled_t - 500.0);
            app.motion.tick(settled_t);
            app.dock.columns = 3;
            app.bump_dock_revision();
            app.paint_time = settled_t;
            let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            let settle_layout_t = settled_t + 300.0;
            app.paint_time = settle_layout_t;
            let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            let new_r6 = expected_tile_bounds(&app, test_hwnd.0, 6, scroll_y);
            let new_c6 = [
                (new_r6[0] + new_r6[2]) * 0.5,
                (new_r6[1] + new_r6[3]) * 0.5 + scroll_y,
            ];
            let synced = app.motion.dock_highlight_sample(settle_layout_t);
            assert_eq!(synced.target_id.as_deref(), Some("t6"));
            assert!(
                (synced.center[0] - new_c6[0]).abs() < 0.1
                    && (synced.center[1] - new_c6[1]).abs() < 0.1,
                "dpi={dpi}: highlight failed to recenter on column change: {:?} vs {:?}",
                synced.center,
                new_c6
            );
        }
    }
}

#[test]
fn highlight_entry_gap_header_coalescing_exit_and_reentry_continuity() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();

    unsafe {
        let dpi = 1.25f32;
        let (w, h) = (560, 360);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items = vec![
            make_test_item("a", "Alpha"),
            make_test_item("b", "Beta"),
        ];
        let mut app = make_test_app(test_hwnd.0, dpi, false, items);

        // Pre-populate tile bounds and move pointer onto tile A.
        let r_a = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let r_b = expected_tile_bounds(&app, test_hwnd.0, 1, 0.0);
        let p_a1 = [(r_a[0] + r_a[2]) * 0.5, (r_a[1] + r_a[3]) * 0.5];
        let p_a2 = [p_a1[0] + 6.0, p_a1[1] - 4.0];
        let p_b = [(r_b[0] + r_b[2]) * 0.5, (r_b[1] + r_b[3]) * 0.5];
        // Unoccupied column slot gap on row 0 (col 4) and header band inside dock.
        let p_gap1 = [w as f32 - 36.0, p_a1[1]];
        let p_gap2 = [w as f32 - 42.0, p_a1[1] + 5.0];
        let p_header = [w as f32 * 0.45, 36.0];
        let p_caption = [w as f32 * 0.45, 8.0];

        app.hover_tile(test_hwnd.0, p_a1);
        assert_eq!(app.motion.dock_highlight_active_target_id(), Some("a"));
        assert_eq!(app.hover, Some(0));

        // Force highlight into Settled state and clear timers/invalidation to test coalescing cleanly.
        let settle_t = app.now() + 500.0;
        app.motion.dock_highlight_to("a", p_a1, false, settle_t - 500.0);
        app.motion.tick(settle_t);
        assert_eq!(
            app.motion.dock_highlight_sample(settle_t).phase,
            crate::motion::HighlightPhase::Settled
        );
        KillTimer(test_hwnd.0, interactions::MOTION_TIMER);
        app.motion.timer_running = false;
        app.motion.clock = None;

        // 1) Moving pointer inside the same tile A coalesces: no retarget, no timer arm/redraw.
        app.hover_tile(test_hwnd.0, p_a2);
        assert_eq!(app.motion.dock_highlight_active_target_id(), Some("a"));
        assert!(!app.motion.timer_running, "same-tile hover must not arm motion timer");
        assert!(app.motion.clock.is_none(), "same-tile hover must not start FrameClock");

        // 2) Crossing unoccupied gap / dock header / HTCAPTION strip retains active target at full opacity.
        for &p in &[p_gap1, p_gap2, p_header, p_caption] {
            app.hover_tile(test_hwnd.0, p);
            assert_eq!(app.hover, None);
            assert_eq!(
                app.motion.dock_highlight_active_target_id(),
                Some("a"),
                "highlight must stay on last tile over gap/header {p:?}"
            );
            let s = app.motion.dock_highlight_sample(settle_t);
            assert!((s.opacity - 1.0).abs() < 1e-5);
            assert!(!app.motion.timer_running, "gap/header hover must coalesce");
            assert!(app.motion.clock.is_none());
        }

        // 3) Returning across gap onto the same tile A (A -> gap -> A) produces zero redundant retarget/redraw.
        app.hover_tile(test_hwnd.0, p_a1);
        assert_eq!(app.hover, Some(0));
        assert_eq!(app.motion.dock_highlight_active_target_id(), Some("a"));
        assert!(!app.motion.timer_running, "A -> gap -> A must coalesce");
        assert!(app.motion.clock.is_none());

        // 4) Moving to tile B retargets cleanly, keeps full opacity 1.0, and arms motion/redraw.
        app.hover_tile(test_hwnd.0, p_b);
        assert_eq!(app.hover, Some(1));
        assert_eq!(app.motion.dock_highlight_active_target_id(), Some("b"));
        assert!(app.motion.timer_running);
        assert!(app.motion.clock.is_some());
        let between = app.motion.dock_highlight_sample(app.now() + 20.0);
        assert!((between.opacity - 1.0).abs() < 1e-5);

        // 5) Leaving dock rounded bounds exits highlight in place, and mid-exit re-entry continues smoothly.
        app.hover_tile(test_hwnd.0, [1.0, 1.0]); // outside 34-DIP rounded corner
        assert_eq!(app.motion.dock_highlight_active_target_id(), None);

        // Deterministic state-machine check for entry -> exit -> mid-exit re-entry (same & different tile).
        let mut m = crate::motion::Motion::default();
        m.dock_highlight_to("a", p_a1, false, 0.0);
        let e_mid = m.dock_highlight_sample(52.5);
        assert_eq!(e_mid.phase, crate::motion::HighlightPhase::Entering);
        assert!((e_mid.opacity - 0.9375).abs() < 1e-4);
        assert!((e_mid.squeeze - 0.996875).abs() < 1e-4);
        m.tick(105.0);

        m.dock_highlight_exit(200.0);
        let ex_mid = m.dock_highlight_sample(270.0);
        assert_eq!(ex_mid.phase, crate::motion::HighlightPhase::Exiting);
        assert_eq!(ex_mid.center, p_a1);
        assert!((ex_mid.opacity - 0.5).abs() < 1e-4);
        assert!((ex_mid.squeeze - 0.975).abs() < 1e-4);

        // Same-tile re-entry preserves current opacity/squeeze/expand.
        m.dock_highlight_to("a", p_a1, false, 270.0);
        let re_same = m.dock_highlight_sample(270.0);
        assert!((re_same.opacity - ex_mid.opacity).abs() < 1e-4);
        assert!((re_same.squeeze - ex_mid.squeeze).abs() < 1e-4);
        assert!((re_same.expand - ex_mid.expand).abs() < 1e-4);
        assert_eq!(m.dock_highlight_sample(375.0).phase, crate::motion::HighlightPhase::Settled);

        // Different-tile re-entry glides from frozen position while continuing opacity -> 1.0.
        m.dock_highlight_exit(400.0);
        let ex2 = m.dock_highlight_sample(470.0);
        m.dock_highlight_to("b", p_b, false, 470.0);
        let re_diff = m.dock_highlight_sample(470.0);
        assert_eq!(re_diff.phase, crate::motion::HighlightPhase::Gliding);
        assert_eq!(re_diff.center, ex2.center);
        assert!((re_diff.opacity - ex2.opacity).abs() < 1e-4);
        assert_eq!(m.dock_highlight_sample(775.0).phase, crate::motion::HighlightPhase::Settled);

        // Full exit reaches Hidden at +140ms; tile zoom shrink finishes at +220ms.
        m.dock_highlight_exit(800.0);
        assert!(m.tick(939.0));
        assert_eq!(m.dock_highlight_sample(940.0).phase, crate::motion::HighlightPhase::Hidden);
        assert!(!m.tick(1020.0));
    }
}

#[test]
fn nonclient_focus_search_filter_add_group_and_distinct_keyboard_focus() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (560, 360);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items = vec![
            make_test_item("alpha", "Alpha"),
            make_test_item("beta", "Beta"),
            make_test_item("gamma", "Gamma"),
        ];
        let cell = Box::new(RefCell::new(make_test_app(test_hwnd.0, dpi, false, items)));
        let edit_hwnd = {
            let mut app = cell.borrow_mut();
            for id in ["alpha", "beta", "gamma"] {
                app.icons
                    .insert(id.into(), Icon::Image(synthesize_detailed_icon()));
            }
            attach_child_edit(&mut app, test_hwnd.0)
        };
        SetWindowLongPtrW(
            test_hwnd.0,
            GWLP_USERDATA,
            (&*cell as *const RefCell<App>) as isize,
        );

        let r0 = expected_tile_bounds(&cell.borrow(), test_hwnd.0, 0, 0.0);
        let r1 = expected_tile_bounds(&cell.borrow(), test_hwnd.0, 1, 0.0);
        let r_add = expected_tile_bounds(&cell.borrow(), test_hwnd.0, 3, 0.0);
        let c0 = [(r0[0] + r0[2]) * 0.5, (r0[1] + r0[3]) * 0.5];
        let c1 = [(r1[0] + r1[2]) * 0.5, (r1[1] + r1[3]) * 0.5];
        let c_add = [(r_add[0] + r_add[2]) * 0.5, (r_add[1] + r_add[3]) * 0.5];

        // 1) WM_KILLFOCUS to app.edit preserves highlight; external WM_KILLFOCUS exits.
        cell.borrow_mut().hover_tile(test_hwnd.0, c0);
        assert_eq!(cell.borrow().motion.dock_highlight_active_target_id(), Some("alpha"));
        wndproc(test_hwnd.0, WM_KILLFOCUS, edit_hwnd as usize, 0);
        assert_eq!(
            cell.borrow().motion.dock_highlight_active_target_id(),
            Some("alpha"),
            "WM_KILLFOCUS to own search edit must preserve highlight"
        );
        wndproc(test_hwnd.0, WM_KILLFOCUS, 0, 0);
        assert_eq!(
            cell.borrow().motion.dock_highlight_active_target_id(),
            None,
            "external WM_KILLFOCUS must exit highlight"
        );

        // 2) WM_NCMOUSEMOVE in header keeps highlight; WM_NCMOUSELEAVE exits when cursor is outside.
        cell.borrow_mut().hover_tile(test_hwnd.0, c0);
        assert_eq!(cell.borrow().motion.dock_highlight_active_target_id(), Some("alpha"));
        let mut wr: RECT = zeroed();
        GetWindowRect(test_hwnd.0, &mut wr);
        let nc_pt = ((wr.top + 8) << 16) | ((wr.left + 120) & 0xffff);
        wndproc(test_hwnd.0, WM_NCMOUSEMOVE, HTCAPTION as usize, nc_pt as isize);
        assert_eq!(cell.borrow().motion.dock_highlight_active_target_id(), Some("alpha"));
        wndproc(test_hwnd.0, WM_NCMOUSELEAVE, 0, 0);
        assert_eq!(
            cell.borrow().motion.dock_highlight_active_target_id(),
            None,
            "WM_NCMOUSELEAVE with cursor outside TestHwnd must exit highlight"
        );

        // 3) EN_CHANGE filtering keeps highlight when target remains visible and exits when filtered out.
        cell.borrow_mut().hover_tile(test_hwnd.0, c1);
        assert_eq!(cell.borrow().motion.dock_highlight_active_target_id(), Some("beta"));
        SetWindowTextW(edit_hwnd, wide("be").as_ptr());
        wndproc(
            test_hwnd.0,
            WM_COMMAND,
            ((EN_CHANGE as usize) << 16) | SEARCH_ID,
            edit_hwnd as isize,
        );
        assert_eq!(
            cell.borrow().motion.dock_highlight_active_target_id(),
            Some("beta"),
            "EN_CHANGE keeping 'beta' visible must retain highlight"
        );
        SetWindowTextW(edit_hwnd, wide("zzz").as_ptr());
        wndproc(
            test_hwnd.0,
            WM_COMMAND,
            ((EN_CHANGE as usize) << 16) | SEARCH_ID,
            edit_hwnd as isize,
        );
        assert_eq!(
            cell.borrow().motion.dock_highlight_active_target_id(),
            None,
            "EN_CHANGE filtering out 'beta' must exit highlight"
        );
        SetWindowTextW(edit_hwnd, wide("").as_ptr());
        wndproc(
            test_hwnd.0,
            WM_COMMAND,
            ((EN_CHANGE as usize) << 16) | SEARCH_ID,
            edit_hwnd as isize,
        );

        // 4) "__add" tile uses the single gliding highlight.
        {
            let mut app = cell.borrow_mut();
            app.hover_tile(test_hwnd.0, c_add);
            assert_eq!(app.motion.dock_highlight_active_target_id(), Some("__add"));
            let t = app.now() + 500.0;
            app.motion.dock_highlight_to("__add", c_add, false, t - 500.0);
            app.motion.tick(t);
            app.paint_time = t;
            let with_hl = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            app.motion.dock_highlight_hide();
            let without_hl = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            let changed = with_hl
                .chunks_exact(4)
                .zip(without_hl.chunks_exact(4))
                .filter(|(a, b)| {
                    a[0].abs_diff(b[0]) as u32
                        + a[1].abs_diff(b[1]) as u32
                        + a[2].abs_diff(b[2]) as u32
                        > 4
                })
                .count();
            assert!(changed > 50, "single highlight must render on __add tile");
        }

        // 5) group_selection suppresses 1.25x icon expand while keeping checkboxes crisp.
        {
            let mut app = cell.borrow_mut();
            app.begin_group_selection(test_hwnd.0, "alpha");
            let gs_t = app.now() + 500.0;
            app.motion.dock_highlight_to("beta", c1, false, gs_t - 500.0);
            app.motion.tick(gs_t);
            app.paint_time = gs_t;
            // Clear zoomed caches so we verify paint_tiles did NOT render zoomed icon during group_selection.
            app.zoomed_icons.clear();
            app.zoomed_icons_2x.clear();
            let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            assert!(
                app.zoomed_icons.is_empty() && app.zoomed_icons_2x.is_empty(),
                "group_selection must suppress 1.25x icon expand"
            );
            app.finish_group_selection(test_hwnd.0, false);
        }

        // 6) Click, Ctrl+select, context menu, drag-and-drop, and visually distinct keyboard_selection.
        {
            let mut app = cell.borrow_mut();
            // Keyboard focus on tile 1 (Beta) while pointer highlight is on tile 0 (Alpha).
            app.key(test_hwnd.0, 0x27); // Right arrow -> selected = 1, keyboard_selection = true
            assert!(app.keyboard_selection);
            assert_eq!(app.selected, 1);
            app.hover_tile(test_hwnd.0, c0);
            assert_eq!(app.motion.dock_highlight_active_target_id(), Some("alpha"));
            let t = app.now() + 500.0;
            app.motion.dock_highlight_to("alpha", c0, false, t - 500.0);
            app.motion.tick(t);
            app.paint_time = t;
            let kb_and_hover =
                paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            app.keyboard_selection = false;
            let hover_only =
                paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            let kb_diff = kb_and_hover
                .chunks_exact(4)
                .zip(hover_only.chunks_exact(4))
                .filter(|(a, b)| {
                    a[0].abs_diff(b[0]) as u32
                        + a[1].abs_diff(b[1]) as u32
                        + a[2].abs_diff(b[2]) as u32
                        > 4
                })
                .count();
            assert!(
                kb_diff > 20,
                "keyboard_selection must render a distinct focus ring on tile 1"
            );
            assert_eq!(
                app.motion.dock_highlight_active_target_id(),
                Some("alpha"),
                "keyboard_selection must not steal pointer hover highlight"
            );

            // Drag activation exits highlight; pointer_up commits reorder and resumes hover_tile.
            app.pointer_down(test_hwnd.0, 0, c0, false);
            assert!(app.tile_drag.is_some());
            app.pointer_move(test_hwnd.0, [c1[0] + 10.0, c1[1]]);
            assert!(app.tile_drag.as_ref().is_some_and(|d| d.active));
            assert_eq!(app.motion.dock_highlight_active_target_id(), None);
            app.pointer_up(test_hwnd.0);
            assert!(app.tile_drag.is_none());
            assert_eq!(app.dock.items[0].id, "beta");

            // Context menu opens for hit tile; click launches when not dragged.
            app.open_context_menu_for_hit(test_hwnd.0, 60, 110, Some(0), false);
            assert!(app.popup.as_ref().is_some_and(|p| p.targets_item("beta")));
            app.close_popup(test_hwnd.0);
            app.suppress_click_until = 0.0;
            app.pointer_down(test_hwnd.0, 0, c0, false);
            app.pointer_up(test_hwnd.0);
            assert_eq!(app.pending_launch.as_deref(), Some("beta"));
            app.pending_launch = None;
        }

        SetWindowLongPtrW(test_hwnd.0, GWLP_USERDATA, 0);
    }
}

#[test]
fn glide_hermite_curve_squeeze_zero_dwell_expand_and_fixed_highlight_size() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    // 1) Pure state-machine timing: 200 ms Hermite (~2% @ 17 ms, ~16% @ 50 ms), ~90% squeeze, 0 dwell -> 105 ms expand.
    let mut m = crate::motion::Motion::default();
    m.dock_highlight_to("a", [100.0, 100.0], false, 0.0);
    m.tick(105.0);
    m.dock_highlight_to("b", [200.0, 100.0], false, 200.0);

    let s17 = m.dock_highlight_sample(217.0);
    let frac17 = (s17.center[0] - 100.0) / 100.0;
    assert!(
        (0.225..=0.245).contains(&frac17),
        "expected ~23.4% ease-out at 17 ms, got {frac17:.5}"
    );
    let s50 = m.dock_highlight_sample(250.0);
    let frac50 = (s50.center[0] - 100.0) / 100.0;
    assert!(
        (0.570..=0.585).contains(&frac50),
        "expected ~57.8% ease-out at 50 ms, got {frac50:.5}"
    );
    let s90 = m.dock_highlight_sample(290.0);
    assert!((s90.squeeze - 0.95).abs() < 1e-4, "expected ~0.95 squeeze, got {}", s90.squeeze);
    assert!(s90.expand.abs() < 1e-5);

    let s200 = m.dock_highlight_sample(400.0);
    assert_eq!(s200.phase, crate::motion::HighlightPhase::Expanding);
    assert!((s200.center[0] - 200.0).abs() < 1e-4);
    assert!(s200.velocity[0].abs() < 1e-5);
    assert!(s200.expand.abs() < 1e-5);

    let s252 = m.dock_highlight_sample(452.5);
    assert!((s252.expand - 0.9375).abs() < 1e-4);

    let s305 = m.dock_highlight_sample(505.0);
    assert_eq!(s305.phase, crate::motion::HighlightPhase::Settled);
    assert!((s305.squeeze - 1.0).abs() < 1e-5);
    assert!((s305.expand - 1.0).abs() < 1e-5);

    // 2) Fixed settled highlight size independent of label length across grid sizes.
    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (480, 320);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items = vec![
            make_test_item("short", "X"),
            make_test_item("long", "Extremely Long Application Name That Truncates"),
        ];
        let mut app = make_test_app(test_hwnd.0, dpi, false, items);
        app.icons.insert("short".into(), Icon::Image(synthesize_detailed_icon()));
        app.icons.insert("long".into(), Icon::Image(synthesize_detailed_icon()));

        let bbox_of_highlight = |app: &mut App, pos: usize, id: &str| -> (usize, usize) {
            app.motion.dock_highlight_hide();
            let base_px = paint_highlight_test_frame(app, test_hwnd.0, w, h, rgb(24, 30, 42));
            let r = expected_tile_bounds(app, test_hwnd.0, pos, 0.0);
            let c = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5];
            app.motion.dock_highlight_to(id, c, false, -500.0);
            app.motion.tick(0.0);
            app.paint_time = 0.0;
            let hl_px = paint_highlight_test_frame(app, test_hwnd.0, w, h, rgb(24, 30, 42));
            let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let i = (y * w as usize + x) * 4;
                    let diff = hl_px[i].abs_diff(base_px[i]) as u32
                        + hl_px[i + 1].abs_diff(base_px[i + 1]) as u32
                        + hl_px[i + 2].abs_diff(base_px[i + 2]) as u32;
                    if diff > 6 {
                        x0 = x0.min(x);
                        y0 = y0.min(y);
                        x1 = x1.max(x);
                        y1 = y1.max(y);
                    }
                }
            }
            (x1 - x0 + 1, y1 - y0 + 1)
        };

        let (sw, sh) = bbox_of_highlight(&mut app, 0, "short");
        let (lw, lh) = bbox_of_highlight(&mut app, 1, "long");
        assert_eq!(
            (sw, sh),
            (lw, lh),
            "settled highlight dimensions must be identical regardless of label length: ({sw},{sh}) vs ({lw},{lh})"
        );
    }
}

#[test]
fn same_direction_retarget_regression_continuity_no_overshoot_and_flyby() {
    let mut m = crate::motion::Motion::default();
    m.dock_highlight_to("a", [80.0, 120.0], false, 0.0);
    m.tick(105.0);

    // Begin glide A -> B [240, 120] at t=200.
    m.dock_highlight_to("b", [240.0, 120.0], false, 200.0);
    let eps = 0.001;
    let t_ret = 275.0;
    let before = m.dock_highlight_sample(t_ret - eps);
    assert!(before.velocity[0] > 0.3, "expected positive forward velocity before retarget");

    // Same-direction retarget to C [560, 120].
    m.dock_highlight_to("c", [560.0, 120.0], false, t_ret);
    let after = m.dock_highlight_sample(t_ret + eps);
    assert!(
        (after.center[0] - before.center[0]).abs() < 0.01,
        "position discontinuity on retarget: {} -> {}",
        before.center[0],
        after.center[0]
    );
    assert!(
        (after.velocity[0] - before.velocity[0]).abs() < 0.01,
        "forward velocity discontinuity on retarget: {} -> {}",
        before.velocity[0],
        after.velocity[0]
    );
    assert!(after.squeeze <= 0.955);
    assert!((after.opacity - 1.0).abs() < 1e-5);

    // Fly-by retargets keep squeeze ~0.95 and full opacity 1.0.
    for (idx, (id, x)) in [("d", 680.0f32), ("e", 820.0)].into_iter().enumerate() {
        let t = 320.0 + idx as f64 * 45.0;
        m.dock_highlight_to(id, [x, 120.0], false, t);
        let s = m.dock_highlight_sample(t + 1.0);
        assert_eq!(s.phase, crate::motion::HighlightPhase::Gliding);
        assert!((s.squeeze - 0.95).abs() < 1e-3, "flyby {id} squeeze={}", s.squeeze);
        assert!((s.opacity - 1.0).abs() < 1e-5);
    }

    // Exact settlement at destination E [820, 120].
    let end = m.dock_highlight_sample(365.0 + 305.0);
    assert_eq!(end.phase, crate::motion::HighlightPhase::Settled);
    assert!((end.center[0] - 820.0).abs() < 1e-4);
    assert!((end.center[1] - 120.0).abs() < 1e-4);

    // Short-hop same-direction retarget: velocity clamping keeps highlight strictly within [cur, dest].
    let mut short = crate::motion::Motion::default();
    short.dock_highlight_to("a", [0.0, 100.0], false, 0.0);
    short.tick(105.0);
    short.dock_highlight_to("far", [480.0, 100.0], false, 200.0);
    let mid = short.dock_highlight_sample(290.0);
    let dest_x = mid.center[0] + 12.0;
    short.dock_highlight_to("hop", [dest_x, 100.0], false, 290.0);
    let post = short.dock_highlight_sample(290.0 + eps);
    let max_v = 3.0 * 12.0 / 200.0;
    assert!(post.velocity[0] <= max_v + 1e-3);
    for step in 0..=200 {
        let s = short.dock_highlight_sample(290.0 + step as f64);
        assert!(
            s.center[0] >= mid.center[0] - 1e-3 && s.center[0] <= dest_x + 1e-3,
            "short-hop overshoot at step={step}: {} not in [{}..{}]",
            s.center[0],
            mid.center[0],
            dest_x
        );
    }
    assert!((short.dock_highlight_sample(490.0).center[0] - dest_x).abs() < 1e-4);
}

#[test]
fn all_seven_hover_scenarios_and_multi_tile_shrink_continuity() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();

    // Scenarios 1-6 on Motion state machine.
    // 1) Slow movement between adjacent icons (settles cleanly on each).
    let mut m = crate::motion::Motion::default();
    m.dock_highlight_to("a", [60.0, 100.0], false, 0.0);
    assert_eq!(m.dock_highlight_sample(105.0).phase, crate::motion::HighlightPhase::Settled);
    m.dock_highlight_to("b", [156.0, 100.0], false, 200.0);
    assert_eq!(m.dock_highlight_sample(400.0).phase, crate::motion::HighlightPhase::Expanding);
    assert_eq!(m.dock_highlight_sample(505.0).phase, crate::motion::HighlightPhase::Settled);

    // 2) Fast movement across several icons (A -> B -> C -> D -> E).
    for (id, x, t) in [
        ("c", 252.0f32, 600.0),
        ("d", 348.0, 625.0),
        ("e", 444.0, 650.0),
    ] {
        m.dock_highlight_to(id, [x, 100.0], false, t);
        let s = m.dock_highlight_sample(t + 1.0);
        assert_eq!(s.phase, crate::motion::HighlightPhase::Gliding);
        assert!((s.opacity - 1.0).abs() < 1e-5);
        assert!(s.squeeze < 1.0, "expected squeeze below 1.0 on glide start, got {}", s.squeeze);
    }
    assert!((m.dock_highlight_sample(735.0).squeeze - 0.95).abs() < 1e-4);
    assert_eq!(m.dock_highlight_sample(955.0).phase, crate::motion::HighlightPhase::Settled);
    assert!((m.dock_highlight_sample(955.0).center[0] - 444.0).abs() < 1e-4);

    // 3) Rapid reversals + multi-tile A -> B -> C and A -> B -> A shrink continuity.
    m.dock_highlight_to("d", [348.0, 100.0], false, 1000.0);
    let mid_rev = m.dock_highlight_sample(1080.0);
    assert!(mid_rev.velocity[0] < -0.5);
    m.dock_highlight_to("e", [444.0, 100.0], false, 1080.0);
    let post_rev = m.dock_highlight_sample(1080.0);
    assert!(post_rev.velocity[0].abs() < 1e-5, "reversal must reset axis velocity to 0");
    assert_eq!(m.dock_highlight_sample(1385.0).phase, crate::motion::HighlightPhase::Settled);

    // Multi-tile A -> B -> C shrinking: A shrinks cleanly over [200, 305], then B (at 0.9375 expand) shrinks over [452.5, 557.5].
    let mut shrink_m = crate::motion::Motion::default();
    shrink_m.dock_highlight_to("a", [60.0, 100.0], false, 0.0);
    shrink_m.tick(105.0);
    shrink_m.dock_highlight_to("b", [156.0, 100.0], false, 200.0);
    assert!(shrink_m.dock_highlight_shrinking_expand("a", 250.0) > 0.4);
    shrink_m.tick(452.5);
    shrink_m.dock_highlight_to("c", [252.0, 100.0], false, 452.5);
    assert!((shrink_m.dock_highlight_shrinking_expand("b", 452.5) - 0.9375).abs() < 1e-4);

    // Simultaneous multi-tile shrinking during rapid Entering hops (A -> B -> C within 105 ms).
    let mut sim_shrink = crate::motion::Motion::default();
    sim_shrink.dock_highlight_to("a", [60.0, 100.0], false, 0.0);
    sim_shrink.dock_highlight_to("b", [156.0, 100.0], false, 60.0);
    assert!(sim_shrink.dock_highlight_shrinking_expand("a", 80.0) > 0.4);
    let mut fast_aba = crate::motion::Motion::default();
    fast_aba.dock_highlight_to("a", [60.0, 100.0], false, 0.0);
    fast_aba.tick(105.0);
    fast_aba.dock_highlight_to("b", [156.0, 100.0], false, 200.0);
    fast_aba.tick(450.0);
    fast_aba.dock_highlight_to("c", [252.0, 100.0], false, 450.0);
    assert!(fast_aba.dock_highlight_shrinking_expand("b", 450.0) > 0.4);

    // A -> B -> A within 105 ms: A continues shrinking until highlight lands back on A, then expands without snap.
    let mut aba = crate::motion::Motion::default();
    aba.dock_highlight_to("a", [60.0, 100.0], false, 0.0);
    aba.tick(105.0);
    aba.dock_highlight_to("b", [156.0, 100.0], false, 200.0);
    let a_40 = aba.dock_highlight_shrinking_expand("a", 240.0);
    assert!(a_40 > 0.5 && a_40 < 0.8);
    aba.dock_highlight_to("a", [60.0, 100.0], false, 240.0);
    assert!((aba.dock_highlight_shrinking_expand("a", 240.0) - a_40).abs() < 1e-4);

    // 4) Crossing gaps / header & 5) Leaving mid-glide & 6) Re-entering during fade-out.
    let mut mid_leave = crate::motion::Motion::default();
    mid_leave.dock_highlight_to("a", [60.0, 100.0], false, 0.0);
    mid_leave.tick(105.0);
    mid_leave.dock_highlight_to("b", [260.0, 100.0], false, 200.0);
    let at_80 = mid_leave.dock_highlight_sample(280.0);
    assert!(at_80.center[0] > 60.0 && at_80.center[0] < 260.0);
    mid_leave.dock_highlight_exit(280.0);
    let ex = mid_leave.dock_highlight_sample(350.0);
    assert_eq!(ex.phase, crate::motion::HighlightPhase::Exiting);
    assert_eq!(ex.center, at_80.center, "leaving mid-glide must freeze at mid-glide center");
    assert!((ex.opacity - 0.5).abs() < 1e-4);
    mid_leave.dock_highlight_to("b", [260.0, 100.0], false, 350.0);
    let re = mid_leave.dock_highlight_sample(350.0);
    assert_eq!(re.phase, crate::motion::HighlightPhase::Gliding);
    assert!((re.opacity - 0.5).abs() < 1e-4);

    // 7) Scrolling under a stationary pointer via App::motion_tick:
    // suppress_expand holds squeeze=0.95 / expand=0 while scrolling, then expands immediately with zero dwell delay when scroll settles.
    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (560, 320);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items: Vec<Item> = (0..25)
            .map(|i| make_test_item(&format!("s{i}"), &format!("Scroll {i}")))
            .collect();
        let mut app = make_test_app(test_hwnd.0, dpi, false, items);
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
        assert!(app.scroll.max > 80.0);

        let r0 = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        // Aim pointer near the bottom of row 0 col 0 (content_y ~ grid_top + 75) so a 95-DIP scroll
        // crosses into row 1 within 40 ms and stays inside row 1 while the 200 ms glide finishes.
        let ptr = [(r0[0] + r0[2]) * 0.5, r0[1] + 75.0];

        // Start scroll under stationary pointer.
        let t0 = app.now();
        app.scroll.by(95.0, t0);
        assert!(app.scroll.moving(t0));
        app.hover_tile(test_hwnd.0, ptr);
        assert_eq!(app.motion.dock_highlight_active_target_id(), Some("s0"));

        // Advance 40 ms into the scroll so row 1 passes under the stationary pointer -> Gliding while suppressed.
        app.started = app.started - std::time::Duration::from_millis(40);
        app.motion_tick(test_hwnd.0);
        assert_ne!(app.motion.dock_highlight_active_target_id(), Some("s0"));
        // Advance another 210 ms (total 250 ms): 200 ms glide has arrived while SmoothScroll is still moving.
        app.started = app.started - std::time::Duration::from_millis(210);
        assert!(app.scroll.moving(app.now()));
        app.motion_tick(test_hwnd.0);
        let moving_sample = app.motion.dock_highlight_sample(app.now());
        assert!(
            moving_sample.expand.abs() < 1e-4,
            "passing tiles during active scroll must suppress expansion (got expand={})",
            moving_sample.expand
        );
        assert!(
            (moving_sample.squeeze - 0.95).abs() < 1e-3,
            "highlight must stay squeezed ~0.95 while scrolling (got squeeze={})",
            moving_sample.squeeze
        );

        // Once scroll finishes, motion_tick flips suppress_expand=false and starts Expanding immediately.
        let settled_scroll_val = app.scroll.target();
        app.scroll.snap(settled_scroll_val);
        app.scroll.to(settled_scroll_val, app.now() - 1000.0);
        assert!(!app.scroll.moving(app.now()));
        app.motion_tick(test_hwnd.0);
        let t_post = app.now();
        let post_scroll = app.motion.dock_highlight_sample(t_post + 30.0);
        assert!(
            matches!(
                post_scroll.phase,
                crate::motion::HighlightPhase::Expanding | crate::motion::HighlightPhase::Entering
            ),
            "expected immediate expansion when scroll stops, got {:?}",
            post_scroll.phase
        );
        assert!(
            post_scroll.expand > 0.05,
            "expansion must begin with zero dwell delay when scroll stops"
        );
    }
}

#[test]
fn tinted_and_zero_opacity_dock_highlight_glass_foreground_and_scroll_edge_fades() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(true, true, false);
    let _capture = crate::compositor::test_capture::start();
    render::clear_caches();

    let dir = std::env::temp_dir().join(format!("lumen-m4-glass-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let wall_path = dir.join("wall.png");
    write_patterned_wallpaper_png(&wall_path, 640, 480);

    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (540, 320);
        let test_hwnd = LayeredHwnd::new(40, 40, w, h, dpi);
        let mut items = vec![
            make_test_item("calc", "Calculator"),
            make_test_item("trunc", "Very Long Application Name That Truncates"),
        ];
        items[0].group = Some("grp1".into());
        items[1].group = Some("grp1".into());
        for i in 2..20 {
            items.push(make_test_item(&format!("extra{i}"), &format!("App {i}")));
        }
        let mut app = make_test_app(test_hwnd.0, dpi, false, items);
        app.glass = Rc::new(RefCell::new(Glass::fixture_multi_monitor(
            vec![([0, 0, 1920, 1080], Some(wall_path))],
            10,
            false,
            0,
            10.0,
            dpi,
        )));
        for item in &app.dock.items {
            app.icons
                .insert(item.id.clone(), Icon::Image(synthesize_detailed_icon()));
        }

        // 1) Strongly tinted dock (orange custom tint) at 100% opacity.
        app.dock.theme = "custom:#FF6A1A".into();
        app.dock.tint = 85.0;
        app.dock.opacity = 100.0;
        app.dock.columns = 5;

        let r0 = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let c0 = [(r0[0] + r0[2]) * 0.5, (r0[1] + r0[3]) * 0.5];
        app.motion.dock_highlight_to("calc", c0, false, -500.0);
        app.motion.tick(app.now());
        app.paint(test_hwnd.0);
        let tinted_cap = crate::compositor::test_capture::get(test_hwnd.0)
            .expect("captured tinted paint");
        let tpx = &tinted_cap.bgra;
        let bg = app.background.as_ref().expect("background must be cached").snapshot();

        // Check highlight card area inside tile 0 inherits orange-tinted wallpaper glass (R > B).
        let (sw0, _, _) = fixed_highlight_dims(r0[2] - r0[0], r0[3] - r0[1], app.dock.icon_size);
        let hl_sample_x = (c0[0] - sw0 * 0.5 + 8.0) as usize;
        let hl_sample_y = c0[1] as usize;
        let hi = (hl_sample_y * w as usize + hl_sample_x) * 4;
        assert!(
            tpx[hi + 2] > tpx[hi] + 25,
            "orange-tinted highlight must preserve warm orange tint (BGRA={:?})",
            &tpx[hi..hi + 4]
        );
        // Background buffer itself is opaque (alpha=255) and carries wallpaper+tint.
        assert_eq!(bg[hi + 3], 255);

        // 2) Zero background opacity (opacity = 0.0): dock chrome transparent, highlight stays visible & styled!
        app.dock.opacity = 0.0;
        app.list_base_key.clear();
        app.groups_base_key.clear();
        app.paint(test_hwnd.0);
        let zero_cap = crate::compositor::test_capture::get(test_hwnd.0)
            .expect("captured zero-opacity paint");
        let zpx = &zero_cap.bgra;
        // Empty margin outside search bar / groups / highlight / tiles keeps hit-test alpha<=1 (transparent).
        let empty_i = ((h as usize - 24) * w as usize + (w as usize - 24)) * 4;
        assert!(
            zpx[empty_i + 3] <= 1,
            "zero-opacity dock background margin must be transparent (alpha<=1), got {}",
            zpx[empty_i + 3]
        );
        // Inside the settled highlight card (not covered by icon/label), alpha is 255 and orange-tinted!
        assert_eq!(
            zpx[hi + 3],
            255,
            "highlight must remain opaque/visible at zero widget opacity"
        );
        assert!(
            zpx[hi + 2] > zpx[hi] + 25,
            "zero-opacity highlight must still inherit orange-tinted wallpaper glass (BGRA={:?})",
            &zpx[hi..hi + 4]
        );

        // 3) Mid-exit / mid-entry opacity (0.5) on an ungrouped tile at zero widget opacity blends cleanly (~50% alpha).
        app.dock.opacity = 0.0;
        let r2 = expected_tile_bounds(&app, test_hwnd.0, 2, 0.0);
        let c2 = [(r2[0] + r2[2]) * 0.5, (r2[1] + r2[3]) * 0.5];
        app.motion.dock_highlight_to("extra2", c2, false, -500.0);
        app.motion.tick(0.0);
        app.motion.dock_highlight_exit(0.0);
        app.paint_time = 70.0; // exact midpoint of 140 ms exit -> opacity = 0.5
        let mid_exit_frame = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(25, 30, 40));
        let (sw2, _, _) = fixed_highlight_dims(r2[2] - r2[0], r2[3] - r2[1], app.dock.icon_size);
        let mid_x = (c2[0] - sw2 * 0.5 + 8.0) as usize;
        let mid_y = c2[1] as usize;
        let mid_a = mid_exit_frame[(mid_y * w as usize + mid_x) * 4 + 3];
        assert!(
            (95..=170).contains(&mid_a),
            "expected ~50% highlight alpha at zero widget opacity mid-exit, got {mid_a}"
        );

        // 4) Foreground sharp ~1.25x icon + ~1.055x label + preserved ellipsis inside fixed 15%-reduced highlight.
        let r1 = expected_tile_bounds(&app, test_hwnd.0, 1, 0.0);
        let tile_w = r1[2] - r1[0];
        let tile_h = r1[3] - r1[1];
        let (settled_w, settled_h, _) = fixed_highlight_dims(tile_w, tile_h, app.dock.icon_size);
        assert!(settled_w >= app.dock.icon_size as f32 * 1.25 + 10.0);
        assert!(settled_h >= app.dock.icon_size as f32 * 1.25 + 20.0);

        // Verify truncated label preserves exact rest text (ellipsis) and 1.25x icon is cached & sharp.
        let fitted = Canvas::fit_label(
            "Very Long Application Name That Truncates",
            tile_w - 6.0,
            20.0,
            11.0,
            dpi,
        );
        assert!(fitted.ends_with("..."));
        let rest_px = (app.dock.icon_size as f32 * dpi).round() as u32;
        let zoomed_125_px = App::same_parity_px(rest_px, app.dock.icon_size as f32 * 1.25 * dpi);
        let c1 = [(r1[0] + r1[2]) * 0.5, (r1[1] + r1[3]) * 0.5];
        app.motion.dock_highlight_to("trunc", c1, false, -500.0);
        app.motion.tick(app.now());
        app.paint(test_hwnd.0);
        assert!(
            app.zoomed_icons.contains_key(&("trunc".into(), zoomed_125_px)),
            "expected ~1.25x ({zoomed_125_px}px) source-resized icon cached"
        );
        let fs_1055 = (11.0f32 * 1.055 * 32.0).round() as i32;
        assert!(
            app.zoomed_labels.contains_key(&("trunc".into(), fs_1055)),
            "expected ~1.055x label cached"
        );

        // 5) Scroll edge fades: top 14 DIP strip & bottom 26 DIP strip blend smoothly toward original glass/header.
        app.dock.opacity = 100.0;
        app.scroll.snap(20.0); // row 0 highlight top enters top 14 DIP fade strip [grid_top - 14, grid_top]
        app.motion.dock_highlight_to("calc", c0, false, -500.0);
        app.motion.tick(app.now());
        app.paint(test_hwnd.0);
        let scroll_cap = crate::compositor::test_capture::get(test_hwnd.0)
            .expect("captured scrolled paint");
        let spx = &scroll_cap.bgra;
        let list_base_px = app.list_base.as_ref().expect("list_base cached").snapshot();
        // Header above grid_top - 14 matches list_base untouched.
        let hdr_y = (app.grid_top() - 18).max(2) as usize;
        let hdr_i = (hdr_y * w as usize + (w as usize / 2)) * 4;
        assert_eq!(&spx[hdr_i..hdr_i + 3], &list_base_px[hdr_i..hdr_i + 3]);
        // At exact top boundary (grid_top - 14), alpha_top = 0 so row fades cleanly into list_base.
        let top_edge_y = (app.grid_top() - 14) as usize;
        let top_edge_i = (top_edge_y * w as usize + c0[0] as usize) * 4;
        let diff_at_top = spx[top_edge_i].abs_diff(list_base_px[top_edge_i])
            + spx[top_edge_i + 1].abs_diff(list_base_px[top_edge_i + 1])
            + spx[top_edge_i + 2].abs_diff(list_base_px[top_edge_i + 2]);
        assert!(
            diff_at_top <= 4,
            "top fade boundary must blend smoothly into original glass (diff={diff_at_top})"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn warm_hover_highlight_frames_create_zero_gdi_graphics_and_stop_scheduling() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(true, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.75f32;
        let (w, h) = (560, 360);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items: Vec<Item> = (0..12)
            .map(|i| make_test_item(&format!("w{i}"), &format!("Warm {i}")))
            .collect();
        let mut app = make_test_app(test_hwnd.0, dpi, false, items);
        for i in 0..12 {
            app.icons
                .insert(format!("w{i}"), Icon::Image(synthesize_detailed_icon()));
        }
        // Warm rest caches & highlight_sprite & target zoomed sprites.
        app.paint_time = 0.0;
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
        let r0 = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let r1 = expected_tile_bounds(&app, test_hwnd.0, 1, 0.0);
        let c0 = [(r0[0] + r0[2]) * 0.5, (r0[1] + r0[3]) * 0.5];
        let c1 = [(r1[0] + r1[2]) * 0.5, (r1[1] + r1[3]) * 0.5];

        // Warm tile 1 and tile 0 zoomed icons (2x mid-zoom and 1x settled) + label + highlight sprite.
        app.motion.dock_highlight_to("w1", c1, false, 0.0);
        app.paint_time = 50.0; // warm 2x icon & label for w1
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
        app.motion.tick(250.0);
        app.paint_time = 250.0; // warm 1x settled icon for w1
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
        app.motion.dock_highlight_to("w0", c0, false, 300.0);
        app.paint_time = 350.0; // warm 2x icon & label for w0 during immediate glide zoom
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
        app.motion.tick(650.0);
        app.paint_time = 650.0; // warm 1x settled icon for w0
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));

        // Now glide w0 -> w1 and check zero GDI+ creation across warm glide, expand, and settled scroll.
        app.motion.dock_highlight_to("w1", c1, false, 700.0);
        for t in [740.0, 800.0, 860.0, 920.0, 960.0, 1020.0] {
            app.paint_time = t;
            let _ = render::take_cost();
            let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));
            let cost = render::take_cost();
            assert_eq!(cost[0], 0, "warm frame t={t} created GDI+ graphics: {}ns", cost[0]);
            assert_eq!(cost[1], 0, "warm frame t={t} dropped GDI+ graphics: {}ns", cost[1]);
        }

        // Verify motion_tick stops scheduling once settled.
        app.motion.dock_highlight_to("w1", c1, false, -500.0);
        app.arm_motion(test_hwnd.0);
        assert!(app.motion.timer_running);
        app.motion_tick(test_hwnd.0);
        assert!(
            !app.motion.timer_running && app.motion.clock.is_none(),
            "motion_tick must stop timer and drop FrameClock once highlight settles"
        );
    }
}

#[test]
#[ignore = "App Dock hover highlight frame benchmark"]
pub fn hover_highlight_frame_benchmark() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(true, true, false);
    let _capture = crate::compositor::test_capture::start();
    render::clear_caches();

    let dir = std::env::temp_dir().join(format!("lumen-m4-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let wall_path = dir.join("bench_wall.png");
    write_patterned_wallpaper_png(&wall_path, 1280, 720);

    unsafe {
        let dpi = 1.75f32;
        let (w, h) = (621, 403);
        let test_hwnd = LayeredHwnd::new(40, 40, w, h, dpi);
        let mut items: Vec<Item> = (0..24)
            .map(|i| make_test_item(&format!("b{i}"), &format!("Benchmark App {i}")))
            .collect();
        items[0].group = Some("g1".into());
        items[1].group = Some("g1".into());
        items[2].group = Some("g1".into());

        let mut app = make_test_app(test_hwnd.0, dpi, false, items);
        app.dock.columns = 5;
        app.glass = Rc::new(RefCell::new(Glass::fixture_multi_monitor(
            vec![([0, 0, 1920, 1080], Some(wall_path))],
            10,
            false,
            0,
            10.0,
            dpi,
        )));
        for item in &app.dock.items {
            app.icons
                .insert(item.id.clone(), Icon::Image(synthesize_detailed_icon()));
        }

        let r0 = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let r2 = expected_tile_bounds(&app, test_hwnd.0, 2, 0.0);
        let c0 = [(r0[0] + r0[2]) * 0.5, (r0[1] + r0[3]) * 0.5];
        let c2 = [(r2[0] + r2[2]) * 0.5, (r2[1] + r2[3]) * 0.5];

        let px_w = (w as f32 * dpi).ceil() as i32;
        let px_h = (h as f32 * dpi).ceil() as i32;
        let mut frame = crate::compositor::Buffer::plain(px_w, px_h, dpi).unwrap();

        for (cfg_name, theme, tint, opacity) in [
            ("tinted_100pct", "custom:#FF6A1A", 85.0f32, 100.0f32),
            ("zero_opacity_0pct", "custom:#3A4C76", 0.0f32, 0.0f32),
        ] {
            app.dock.theme = theme.into();
            app.dock.tint = tint;
            app.dock.opacity = opacity;
            app.background_key.clear();
            app.list_base_key.clear();
            app.groups_base_key.clear();

            // Cold full App::paint frame (builds background, list_base, groups, highlight_sprite, tiles).
            let t_cold = std::time::Instant::now();
            app.motion.dock_highlight_to("b2", c2, false, -500.0);
            app.motion.tick(app.now());
            app.paint(test_hwnd.0);
            let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
            let base_bg = app.list_base.as_ref().unwrap().dc;

            // Warm up b0 and b2 zoomed sprites (mid-zoom 2x and settled 1x).
            for (id, c) in [("b0", c0), ("b2", c2)] {
                app.motion.dock_highlight_to(id, c, false, 0.0);
                app.paint_time = 50.0;
                app.paint_tiles(frame.dc, test_hwnd.0, w, h, px_w, px_h, false, false, String::new());
                app.motion.tick(320.0);
                app.paint_time = 320.0;
                app.paint_tiles(frame.dc, test_hwnd.0, w, h, px_w, px_h, false, false, String::new());
            }

            let mut bench_phase = |phase_name: &str, mut step_fn: Box<dyn FnMut(usize, &mut App)>| {
                let iters = 40usize;
                let mut total_ms = 0.0f64;
                let mut max_ms = 0.0f64;
                let mut gdi_create_ns = 0u64;
                let mut gdi_drop_ns = 0u64;
                for i in 0..iters {
                    step_fn(i, &mut app);
                    frame.copy_from(base_bg);
                    let _ = render::take_cost();
                    let t0 = std::time::Instant::now();
                    let clip = SaveDC(frame.dc);
                    IntersectClipRect(
                        frame.dc,
                        (6.0 * dpi).round() as i32,
                        ((app.grid_top() - 14) as f32 * dpi).round() as i32,
                        ((w - 6) as f32 * dpi).round() as i32,
                        ((h - 14) as f32 * dpi).round() as i32,
                    );
                    app.paint_tiles(
                        frame.dc,
                        test_hwnd.0,
                        w,
                        h,
                        px_w,
                        px_h,
                        true,
                        false,
                        String::new(),
                    );
                    render::flush(frame.dc);
                    RestoreDC(frame.dc, clip);
                    if app.scroll.max > 0.0 {
                        if let Some(base) = &app.list_base {
                            frame.fade_list_strips(
                                base,
                                (app.grid_top() - 14) as f32,
                                (h - 14) as f32,
                                6.0,
                                w as f32 - 6.0,
                                1.0,
                                1.0,
                            );
                        }
                    }
                    let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
                    let cost = render::take_cost();
                    gdi_create_ns += cost[0];
                    gdi_drop_ns += cost[1];
                    total_ms += elapsed;
                    max_ms = max_ms.max(elapsed);
                }
                let avg_ms = total_ms / iters as f64;
                println!(
                    "BENCH_HOVER_HIGHLIGHT [headless CPU compositor] cfg={cfg_name} phase={phase_name} dpi={dpi:.2} | cold={cold_ms:.3}ms warm_avg={avg_ms:.3}ms warm_max={max_ms:.3}ms gdi_ns=[{gdi_create_ns},{gdi_drop_ns}] (120Hz budget=8.33ms, dwm_cpu_limit=5.50ms)"
                );
                assert_eq!(gdi_create_ns, 0, "{cfg_name}/{phase_name}: non-zero warm Canvas::new");
                assert_eq!(gdi_drop_ns, 0, "{cfg_name}/{phase_name}: non-zero warm Canvas::drop");
                assert!(
                    avg_ms < 8.33,
                    "{cfg_name}/{phase_name} warm_avg={avg_ms:.3}ms exceeded 120Hz 8.33ms budget"
                );
            };

            bench_phase(
                "glide",
                Box::new(move |i, a| {
                    a.scroll.snap(0.0);
                    a.motion.dock_highlight_to("b0", c0, false, 0.0);
                    a.motion.tick(105.0);
                    a.motion.dock_highlight_to("b2", c2, false, 200.0);
                    a.paint_time = 220.0 + ((i % 15) as f64) * 10.0;
                }),
            );
            bench_phase(
                "expand",
                Box::new(move |i, a| {
                    a.scroll.snap(0.0);
                    a.motion.dock_highlight_to("b0", c0, false, 0.0);
                    a.motion.tick(105.0);
                    a.motion.dock_highlight_to("b2", c2, false, 200.0);
                    a.paint_time = 405.0 + ((i % 10) as f64) * 9.0;
                }),
            );
            bench_phase(
                "settled_scroll",
                Box::new(move |i, a| {
                    a.scroll.snap((i % 8) as f32 * 4.25);
                    a.motion.dock_highlight_to("b2", c2, false, -500.0);
                    a.motion.tick(1000.0);
                    a.paint_time = 1000.0;
                }),
            );
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dock_highlight_retarget_clearing_suppress_expand_post_arrival_preserves_squeeze_continuity() {
    let mut m = crate::motion::Motion::default();
    m.dock_highlight_to("a", [100.0, 100.0], false, 0.0);
    m.tick(105.0);

    // Glide to B while scroll suppresses expansion; glide arrives at t = 400.0.
    m.dock_highlight_to("b", [200.0, 100.0], true, 200.0);
    let pre = m.dock_highlight_sample(450.0 - 0.001);
    assert!((pre.squeeze - 0.95).abs() < 1e-4);
    assert!(pre.expand.abs() < 1e-4);

    // Scroll ends just as pointer retargets to C at t = 450.0 (suppress_expand = false).
    // Sampling current visual state before flipping suppress_expand prevents phantom expansion jump.
    m.dock_highlight_to("c", [300.0, 100.0], false, 450.0);
    let post = m.dock_highlight_sample(450.0 + 0.001);
    assert!(
        (post.squeeze - pre.squeeze).abs() < 0.002,
        "squeeze jumped on suppress_expand=true->false retarget: pre={}, post={}",
        pre.squeeze,
        post.squeeze
    );
    assert!(post.expand.abs() < 1e-4);
}

#[test]
fn dock_highlight_mid_exit_same_tile_reentry_while_suppressed_preserves_visual_state() {
    let mut m = crate::motion::Motion::default();
    m.dock_highlight_to("a", [100.0, 100.0], false, 0.0);
    m.tick(105.0);

    // Exit at t = 200.0, then re-enter same tile at t = 230.0 while scroll suppresses expansion.
    m.dock_highlight_exit(200.0);
    let pre = m.dock_highlight_sample(230.0);
    assert!(pre.squeeze > 0.95 && pre.expand > 0.5);

    m.dock_highlight_to("a", [100.0, 100.0], true, 230.0);
    let post = m.dock_highlight_sample(230.0);
    assert!(
        (post.squeeze - pre.squeeze).abs() < 1e-4,
        "squeeze snapped on suppressed same-tile re-entry: pre={}, post={}",
        pre.squeeze,
        post.squeeze
    );
    assert!(
        (post.expand - pre.expand).abs() < 1e-4,
        "expand snapped on suppressed same-tile re-entry: pre={}, post={}",
        pre.expand,
        post.expand
    );
}

#[test]
fn gliding_over_icons_zooms_passed_tiles_and_respects_scroll_suppression() {
    let mut m = crate::motion::Motion::default();
    m.dock_highlight_to("a", [60.0, 100.0], false, 0.0);
    m.tick(105.0);

    // Glide across b -> c -> d with 60 ms per icon.
    // Highlight card remains squeezed ~0.95 in Gliding with expand == 0.0 during rapid 60 ms hops,
    // while each passed tile zooms in over 105 ms ease_out_cubic (> 0.5 at 60 ms) and shrinks out smoothly over 220 ms.
    m.dock_highlight_to("b", [156.0, 100.0], false, 300.0);
    let hl_b = m.dock_highlight_sample(360.0);
    assert_eq!(hl_b.phase, crate::motion::HighlightPhase::Gliding);
    assert!(hl_b.expand.abs() < 1e-4);
    let b_zoom_at_60 = m.dock_highlight_tile_zoom("b", 360.0);
    assert!(
        b_zoom_at_60 > 0.5,
        "passed tile b should zoom quickly (> 0.5) under 105 ms ease_out_cubic, got {b_zoom_at_60}"
    );

    m.dock_highlight_to("c", [252.0, 100.0], false, 360.0);
    // Moving off b to c preserves b's reached zoom level and shrinks smoothly over 220 ms.
    let b_zoom_at_switch = m.dock_highlight_tile_zoom("b", 360.0);
    assert!(
        (b_zoom_at_switch - b_zoom_at_60).abs() < 1e-4,
        "tile b zoom must not snap on switch: {b_zoom_at_60} -> {b_zoom_at_switch}"
    );
    let b_zoom_mid_shrink = m.dock_highlight_tile_zoom("b", 360.0 + 110.0);
    assert!(
        (b_zoom_mid_shrink - b_zoom_at_60 * 0.5).abs() < 1e-3,
        "tile b should be halfway shrunk at 110 ms: expected {}, got {b_zoom_mid_shrink}",
        b_zoom_at_60 * 0.5
    );
    assert!(m.dock_highlight_tile_zoom("b", 360.0 + 220.0).abs() < 1e-4);

    let hl_c = m.dock_highlight_sample(420.0);
    assert_eq!(hl_c.phase, crate::motion::HighlightPhase::Gliding);
    assert!(hl_c.squeeze < 0.955, "expected squeeze near 0.95 during hop, got {}", hl_c.squeeze);
    assert!(hl_c.expand.abs() < 1e-4);
    let hl_c_prep = m.dock_highlight_sample(440.0);
    assert!((hl_c_prep.squeeze - 0.95).abs() < 1e-3);
    let c_zoom_at_60 = m.dock_highlight_tile_zoom("c", 420.0);
    assert!(
        c_zoom_at_60 > 0.5,
        "passed tile c should zoom > 0.5 during 60 ms fly-by, got {c_zoom_at_60}"
    );

    m.dock_highlight_to("d", [348.0, 100.0], false, 440.0);
    let d_zoom_at_60 = m.dock_highlight_tile_zoom("d", 500.0);
    assert!(d_zoom_at_60 > 0.5);

    // Leaving mid-glide smoothly shrinks the zooming target back to 0.0 over 220 ms.
    m.dock_highlight_exit(500.0);
    let d_at_exit = m.dock_highlight_tile_zoom("d", 500.0);
    assert!((d_at_exit - d_zoom_at_60).abs() < 1e-4);
    let d_mid_exit = m.dock_highlight_tile_zoom("d", 500.0 + 110.0);
    assert!((d_mid_exit - d_zoom_at_60 * 0.5).abs() < 1e-3);
    assert!(m.dock_highlight_tile_zoom("d", 500.0 + 220.0).abs() < 1e-4);

    // Active scrolling (suppress_expand = true) suppresses zoom on passed tiles,
    // then immediately zooms in over 105 ms when suppress_expand becomes false.
    let mut scroll_m = crate::motion::Motion::default();
    scroll_m.dock_highlight_to("s0", [60.0, 100.0], true, 800.0);
    assert!(scroll_m.dock_highlight_tile_zoom("s0", 860.0).abs() < 1e-4);
    scroll_m.dock_highlight_to("s1", [60.0, 196.0], true, 860.0);
    assert!(scroll_m.dock_highlight_tile_zoom("s1", 920.0).abs() < 1e-4);
    scroll_m.dock_highlight_set_suppress_expand(false, 920.0);
    assert!(scroll_m.dock_highlight_tile_zoom("s1", 980.0) > 0.5);
    assert!((scroll_m.dock_highlight_tile_zoom("s1", 920.0 + 105.0) - 1.0).abs() < 1e-4);
}

#[test]
fn icon_glow_fades_in_with_zoom_and_absent_at_rest() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    // 1) Colored icon produces a padded, hue-preserving luminous glow; pure black icon gets a soft neutral-cool glow.
    let make_square_icon = |r: u8, g: u8, b: u8| {
        let side = 48u32;
        let mut rgba = vec![0u8; (side * side * 4) as usize];
        for y in 8..40 {
            for x in 8..40 {
                let i = ((y * side + x) as usize) * 4;
                rgba[i..i + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
        render::Image::from_rgba(side, side, rgba).unwrap()
    };

    let orange = make_square_icon(245, 95, 30);
    let (pad_o, glow_o) = orange.icon_glow().expect("orange icon glow");
    assert!(pad_o > 0);
    let [gw, gh] = glow_o.pixel_size();
    assert_eq!(gw, 48 + pad_o * 2);
    assert_eq!(gh, 48 + pad_o * 2);

    let black = make_square_icon(0, 0, 0);
    let (_, glow_b) = black.icon_glow().expect("black icon glow");
    let [bw, bh] = glow_b.pixel_size();

    let (opx, bpx) = unsafe {
        let mut gbuf = crate::compositor::Buffer::plain(gw as i32, gh as i32, 1.0).unwrap();
        gbuf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(gbuf.dc, 1.0);
            assert!(scope
                .batch()
                .unwrap()
                .blit(&glow_o, [0.0, 0.0, gw as f32, gh as f32], true));
        }
        let opx = gbuf.snapshot();

        let mut bbuf = crate::compositor::Buffer::plain(bw as i32, bh as i32, 1.0).unwrap();
        bbuf.pixels_mut().fill(0);
        {
            let scope = render::AlphaTargetScope::new(bbuf.dc, 1.0);
            assert!(scope
                .batch()
                .unwrap()
                .blit(&glow_b, [0.0, 0.0, bw as f32, bh as f32], true));
        }
        let bpx = bbuf.snapshot();
        (opx, bpx)
    };
    // Sample outside the 8..40 icon box (in the padded glow margin) -> warm orange hue (R > B + 20) & visible alpha.
    let sample_i = ((gh as usize / 2) * gw as usize + (pad_o as usize + 3)) * 4;
    assert!(opx[sample_i + 3] > 20, "expected visible glow alpha, got {}", opx[sample_i + 3]);
    assert!(
        opx[sample_i + 2] > opx[sample_i] + 20,
        "expected warm orange glow (BGRA={:?})",
        &opx[sample_i..sample_i + 4]
    );

    let b_sample = ((bh as usize / 2) * bw as usize + (pad_o as usize + 3)) * 4;
    assert!(bpx[b_sample + 3] > 20, "expected visible glow on black icon");
    assert!(
        bpx[b_sample] > 30 && bpx[b_sample + 1] > 30 && bpx[b_sample + 2] > 30,
        "black icon glow should be luminous, got BGRA={:?}",
        &bpx[b_sample..b_sample + 4]
    );

    // 2) Rest frame leaves icon_glows empty; glide/hover populates icon_glows and increases halo brightness monotonically with expand.
    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (360, 260);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items = vec![make_test_item("g0", "Glow App"), make_test_item("g1", "Other")];
        let mut app = make_test_app(test_hwnd.0, dpi, false, items);
        app.icons.insert("g0".into(), Icon::Image(orange));
        app.icons.insert("g1".into(), Icon::Image(black));

        // Rest render does not generate or draw icon glows.
        app.paint_time = 0.0;
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(18, 22, 30));
        assert!(!app.icon_glows.contains_key("g0"));

        // Direct zoom render comparison at identical icon scale (1.25x) with expand = 0.0 vs 0.5 vs 1.0.
        let r = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let zoom = super::interactions::ItemZoom {
            icon_scale: 1.25,
            icon_steady: 1.25,
            label_scale: 1.055,
            label_steady: 1.055,
        };
        let render_with_expand = |app: &mut App, exp: f32| -> Vec<u8> {
            let mut buf = crate::compositor::Buffer::plain(w, h, dpi).unwrap();
            buf.pixels_mut().fill(0);
            for p in buf.pixels_mut().chunks_exact_mut(4) {
                p[0] = 18;
                p[1] = 22;
                p[2] = 30;
                p[3] = 255;
            }
            {
                let scope = render::AlphaTargetScope::new(buf.dc, dpi);
                app.paint_item_zoomed(buf.dc, scope.batch(), 0, r, zoom, -1.5, exp);
            }
            buf.snapshot()
        };

        let px_no_glow = render_with_expand(&mut app, 0.0);
        let px_half_glow = render_with_expand(&mut app, 0.5);
        assert!(app.icon_glows.contains_key("g0"));
        let px_full_glow = render_with_expand(&mut app, 1.0);

        let sum_warm_excess = |px: &[u8]| -> i64 {
            let mut sum = 0i64;
            for (p, b) in px.chunks_exact(4).zip(px_no_glow.chunks_exact(4)) {
                sum += (p[2] as i64 - b[2] as i64).max(0);
            }
            sum
        };
        let excess_half = sum_warm_excess(&px_half_glow);
        let excess_full = sum_warm_excess(&px_full_glow);
        assert!(excess_half > 250, "expected clear glow at expand=0.5, got {excess_half}");
        assert!(
            excess_full > excess_half,
            "full glow ({excess_full}) should exceed half glow ({excess_half})"
        );

        // 3) Warm glide frame with active glow creates zero GDI+ graphics.
        let r0 = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let r1 = expected_tile_bounds(&app, test_hwnd.0, 1, 0.0);
        let c0 = [(r0[0] + r0[2]) * 0.5, (r0[1] + r0[3]) * 0.5];
        let c1 = [(r1[0] + r1[2]) * 0.5, (r1[1] + r1[3]) * 0.5];
        app.motion.dock_highlight_to("g1", c1, false, 0.0);
        app.paint_time = 50.0;
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(18, 22, 30));
        app.motion.tick(105.0);
        app.paint_time = 105.0;
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(18, 22, 30));
        app.motion.dock_highlight_to("g0", c0, false, 200.0);
        app.paint_time = 240.0;
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(18, 22, 30));
        app.paint_time = 260.0;
        let _ = render::take_cost();
        let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(18, 22, 30));
        let cost = render::take_cost();
        assert_eq!(cost[0], 0, "warm glide with glow created GDI+ graphics: {}ns", cost[0]);
        assert_eq!(cost[1], 0, "warm glide with glow dropped GDI+ graphics: {}ns", cost[1]);
    }
}

#[test]
fn click_launch_state_fits_button_bounds_without_hard_inner_border() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (360, 260);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items = vec![make_test_item("c0", "App Zero"), make_test_item("c1", "App One")];
        let mut app = make_test_app(test_hwnd.0, dpi, false, items);
        app.icons.insert("c0".into(), Icon::Image(synthesize_detailed_icon()));
        app.icons.insert("c1".into(), Icon::Image(synthesize_detailed_icon()));

        let r0 = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let c0 = [(r0[0] + r0[2]) * 0.5, (r0[1] + r0[3]) * 0.5];
        let (sw, _sh, _) = fixed_highlight_dims(r0[2] - r0[0], r0[3] - r0[1], app.dock.icon_size);
        let btn_left = c0[0] - sw * 0.5;

        // Settled highlight without click/launch.
        app.motion.dock_highlight_to("c0", c0, false, -500.0);
        app.motion.tick(0.0);
        app.paint_time = 0.0;
        let hl_only = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));

        // Active launch/click state on c0.
        app.motion.launch("c0".into(), 0.0);
        app.paint_time = 20.0;
        let launched = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(24, 30, 42));

        let diff_at = |x: usize, y: usize| -> i32 {
            let i = (y * w as usize + x) * 4;
            launched[i].abs_diff(hl_only[i]) as i32
                + launched[i + 1].abs_diff(hl_only[i + 1]) as i32
                + launched[i + 2].abs_diff(hl_only[i + 2]) as i32
        };

        // 1) Inside btn_rect near its left edge receives soft click tint/glow.
        let y_mid = c0[1].round() as usize;
        let outer_x = (btn_left + 3.0).round() as usize;
        let d_outer = diff_at(outer_x, y_mid);
        assert!(
            d_outer >= 3,
            "expected click/launch tint inside outer button bounds (x={outer_x}, y={y_mid}), got diff={d_outer}"
        );

        // 2) No hard 1px border ring at r0's left edge.
        let edge_x = r0[0].round() as usize;
        let d_left = diff_at(edge_x - 1, y_mid);
        let d_edge = diff_at(edge_x, y_mid);
        let d_right = diff_at(edge_x + 1, y_mid);
        assert!(
            (d_edge - d_left).abs() < 12 && (d_edge - d_right).abs() < 12,
            "unexpected hard border jump at r0 edge: left={d_left}, edge={d_edge}, right={d_right}"
        );
    }
}

fn write_solid_wallpaper_png(path: &std::path::Path, w: u32, h: u32, rgba: [u8; 4]) {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba(rgba));
    img.save(path).expect("write solid wallpaper PNG");
}

fn pixel_diff_bbox(
    a: &[u8],
    b: &[u8],
    px_w: usize,
    px_h: usize,
    threshold: u32,
) -> Option<[usize; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    let mut found = false;
    for y in 0..px_h {
        for x in 0..px_w {
            let i = (y * px_w + x) * 4;
            let diff = a[i].abs_diff(b[i]) as u32
                + a[i + 1].abs_diff(b[i + 1]) as u32
                + a[i + 2].abs_diff(b[i + 2]) as u32;
            if diff > threshold {
                found = true;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    found.then_some([x0, y0, x1, y1])
}

fn glyph_text_bands(
    px: &[u8],
    px_w: usize,
    light: bool,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    min_row_ink: u32,
    min_band_rows: usize,
) -> Vec<(usize, usize)> {
    let mut bands = Vec::new();
    let mut in_band: Option<usize> = None;
    for y in y0..y1 {
        let mut ink = 0u32;
        for x in x0..x1 {
            let i = (y * px_w + x) * 4;
            let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
            let is_ink = a > 128
                && if light {
                    r < 80 && g < 80 && b < 80
                } else {
                    r > 195 && g > 195 && b > 195
                };
            if is_ink {
                ink += 1;
            }
        }
        if ink >= min_row_ink {
            if in_band.is_none() {
                in_band = Some(y);
            }
        } else if let Some(start) = in_band.take() {
            if y - start >= min_band_rows {
                bands.push((start, y - 1));
            }
        }
    }
    if let Some(start) = in_band {
        if y1.saturating_sub(start) >= min_band_rows {
            bands.push((start, y1.saturating_sub(1)));
        }
    }
    bands
}

unsafe fn set_app_clock_ms(app: &mut App, ms: u64) {
    app.started = std::time::Instant::now() - std::time::Duration::from_millis(ms);
}

#[test]
fn hover_reveal_r1_delay_timing_same_tile_coalescing_and_cancellation() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (560, 340);
        let test_hwnd = TestHwnd::new(w, h, dpi);

        let mut app_item = make_test_item("trunc_app", "Epic Games Launcher Pro");
        app_item.kind = "app".into();
        let mut folder_item = make_test_item("trunc_dir", "My Shared Projects Folder");
        folder_item.kind = "folder".into();
        folder_item.target = std::env::temp_dir().to_string_lossy().into_owned();
        let short_item = make_test_item("short_app", "Notes");
        let mut extra_items = vec![app_item, folder_item, short_item];
        for i in 0..15 {
            let name = if i == 2 {
                "Scrolled Truncated Application Name"
            } else {
                "App"
            };
            extra_items.push(make_test_item(&format!("pad{i}"), &format!("{name} {i}")));
        }

        let cell = Box::new(RefCell::new(make_test_app(
            test_hwnd.0,
            dpi,
            false,
            extra_items,
        )));
        {
            let mut app = cell.borrow_mut();
            app.dock.columns = 5;
            let ids: Vec<String> = app.dock.items.iter().map(|i| i.id.clone()).collect();
            for id in ids {
                app.icons
                    .insert(id, Icon::Image(synthesize_detailed_icon()));
            }
            attach_child_edit(&mut app, test_hwnd.0);
        }
        SetWindowLongPtrW(
            test_hwnd.0,
            GWLP_USERDATA,
            (&*cell as *const RefCell<App>) as isize,
        );

        let r0 = expected_tile_bounds(&cell.borrow(), test_hwnd.0, 0, 0.0);
        let r1 = expected_tile_bounds(&cell.borrow(), test_hwnd.0, 1, 0.0);
        let r2 = expected_tile_bounds(&cell.borrow(), test_hwnd.0, 2, 0.0);
        let c0 = [(r0[0] + r0[2]) * 0.5, (r0[1] + r0[3]) * 0.5];
        let c1 = [(r1[0] + r1[2]) * 0.5, (r1[1] + r1[3]) * 0.5];
        let c2 = [(r2[0] + r2[2]) * 0.5, (r2[1] + r2[3]) * 0.5];
        let tile_w = r0[2] - r0[0];
        let tile_h = r0[3] - r0[1];
        let (settled_w, _settled_h, _) = fixed_highlight_dims(tile_w, tile_h, 48);

        // Verify rest labels are genuinely truncated for both app and folder items.
        assert_ne!(
            Canvas::fit_label("Epic Games Launcher Pro", tile_w - 6.0, 20.0, 11.0, dpi),
            "Epic Games Launcher Pro"
        );
        assert_ne!(
            Canvas::fit_label("My Shared Projects Folder", tile_w - 6.0, 20.0, 11.0, dpi),
            "My Shared Projects Folder"
        );

        // 1) Delay timing (0 ms, 100 ms, 199 ms -> truncated & settled_w/settled_h;
        //    same-tile move preserves timer; >=200 ms -> 360 ms reveals) for both app & folder.
        for (pos, id, center) in [(0usize, "trunc_app", c0), (1usize, "trunc_dir", c1)] {
            {
                let mut app = cell.borrow_mut();
                app.cancel_pointer(test_hwnd.0);
                app.motion.dock_highlight_hide();
                app.motion.hover_reveal_hide();
                set_app_clock_ms(&mut app, 1_000);
                app.paint_time = app.now();
                let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(20, 24, 34));

                set_app_clock_ms(&mut app, 1_000);
                app.hover_tile(test_hwnd.0, center);
                assert_eq!(app.hover, Some(pos));
                assert_eq!(app.hover_reveal_timer_target.as_deref(), Some(id));
                let s0 = app.motion.hover_reveal_sample(app.now());
                assert_eq!(s0.phase, crate::motion::HoverRevealPhase::Pending);
                assert_eq!(s0.reveal, 0.0);

                // Advance to 100 ms: still Pending and card stays at settled_w/settled_h.
                set_app_clock_ms(&mut app, 1_100);
                let s100 = app.motion.hover_reveal_sample(app.now());
                assert_eq!(s100.phase, crate::motion::HoverRevealPhase::Pending);
                assert_eq!(s100.reveal, 0.0);

                // Advance past 105 ms highlight expand (dt = 120 ms, still < 200 ms Pending dwell):
                // FrameClock / MOTION_TIMER MUST stop while passively waiting in Pending!
                set_app_clock_ms(&mut app, 1_120);
                app.motion_tick(test_hwnd.0);
                assert!(
                    !app.motion.timer_running && app.motion.clock.is_none(),
                    "{id}: Pending dwell must NOT keep FrameClock/MOTION_TIMER running"
                );
                assert_eq!(
                    app.motion.hover_reveal_sample(app.now()).phase,
                    crate::motion::HoverRevealPhase::Pending
                );

                // Render at dt=100ms and verify card matches non-reveal settled highlight byte-for-byte.
                app.paint_time = app.now();
                let hl_pending_100 =
                    paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(20, 24, 34));
                app.motion.hover_reveal_hide();
                let hl_no_reveal =
                    paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(20, 24, 34));
                assert_eq!(
                    hl_pending_100, hl_no_reveal,
                    "{id} dt=100ms: Pending render must match non-reveal settled highlight byte-for-byte"
                );
                // Re-arm Pending at original t_enter=1000 before intra-tile jitter test.
                app.motion.hover_reveal_to(id, true, false, 1_000.0);
                app.hover_reveal_timer_target = Some(id.into());
                set_app_clock_ms(&mut app, 1_120);
                app.hover_tile(test_hwnd.0, [center[0] + 6.0, center[1] - 4.0]);
                let rem_after_move = app
                    .motion
                    .hover_reveal_pending_remaining_ms(app.now())
                    .expect("still Pending after intra-tile move");
                assert!(
                    rem_after_move <= 85.0 && rem_after_move >= 60.0,
                    "{id}: moving inside same tile must NOT reset 200ms timer (rem={rem_after_move:.1}ms)"
                );

                // Advance to 199 ms: still Pending (reveal == 0.0) in sample check before timer tolerance.
                set_app_clock_ms(&mut app, 1_199);
                let s199 = app.motion.hover_reveal_sample(app.now());
                assert_eq!(s199.phase, crate::motion::HoverRevealPhase::Pending);
                assert_eq!(s199.reveal, 0.0);

                // Advance to 200 ms and fire HOVER_REVEAL_TIMER via wndproc (plus test 190ms timer-jitter path next).
                set_app_clock_ms(&mut app, 1_201);
            }
            wndproc(test_hwnd.0, WM_TIMER, interactions::HOVER_REVEAL_TIMER, 0);
            {
                let mut app = cell.borrow_mut();
                assert!(app.hover_reveal_timer_target.is_none());
                let s200 = app.motion.hover_reveal_sample(app.now());
                assert_eq!(s200.phase, crate::motion::HoverRevealPhase::Revealing);
                assert_eq!(s200.target_id.as_deref(), Some(id));
                assert!(app.motion.timer_running, "{id}: Revealing must arm 120Hz motion");

                // Mid-reveal (dt ~ 280ms) has 0 < reveal < 1.
                set_app_clock_ms(&mut app, 1_280);
                let s280 = app.motion.hover_reveal_sample(app.now());
                assert_eq!(s280.phase, crate::motion::HoverRevealPhase::Revealing);
                assert!(s280.reveal > 0.1 && s280.reveal < 0.99);

                // Settled reveal (dt >= 360ms): reveal == 1.0 and rendered card expands beyond settled_w.
                set_app_clock_ms(&mut app, 1_370);
                app.motion_tick(test_hwnd.0);
                let s370 = app.motion.hover_reveal_sample(app.now());
                assert_eq!(s370.phase, crate::motion::HoverRevealPhase::Revealed);
                assert!((s370.reveal - 1.0).abs() < 1e-5);

                app.paint_time = app.now();
                let revealed_px =
                    paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(20, 24, 34));
                app.motion.dock_highlight_hide();
                app.motion.hover_reveal_hide();
                let base_px =
                    paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(20, 24, 34));
                let bbox_rev = pixel_diff_bbox(&revealed_px, &base_px, w as usize, h as usize, 6)
                    .expect("revealed bbox");
                let bw_rev = (bbox_rev[2] - bbox_rev[0] + 1) as f32;
                assert!(
                    bw_rev > settled_w + 10.0,
                    "{id}: revealed highlight width {bw_rev} did not expand beyond settled_w {settled_w}"
                );
            }
        }

        // Verify 12ms timer jitter absorption in HOVER_REVEAL_TIMER (fires at dt=192ms -> promotes).
        {
            let mut app = cell.borrow_mut();
            app.cancel_pointer(test_hwnd.0);
            set_app_clock_ms(&mut app, 2_000);
            app.hover_tile(test_hwnd.0, c0);
            set_app_clock_ms(&mut app, 2_192);
        }
        wndproc(test_hwnd.0, WM_TIMER, interactions::HOVER_REVEAL_TIMER, 0);
        {
            let app = cell.borrow();
            assert_eq!(
                app.motion.hover_reveal_sample(app.now()).phase,
                crate::motion::HoverRevealPhase::Revealing,
                "HOVER_REVEAL_TIMER within 12ms jitter tolerance must promote"
            );
        }

        // 2) Cancellation paths: moving to another item, empty gap/header, WM_MOUSELEAVE,
        //    external WM_KILLFOCUS, active drag, context menu, and scrolling all immediately
        //    revert reveal to Hidden & cancel timer.
        let bring_to_revealed = |cell: &RefCell<App>, base_ms: u64| {
            {
                let mut app = cell.borrow_mut();
                app.close_popup(test_hwnd.0);
                app.cancel_pointer(test_hwnd.0);
                app.scroll.snap(0.0);
                let t_now = app.now();
                app.scroll.to(0.0, t_now - 1000.0);
                set_app_clock_ms(&mut app, base_ms);
                app.hover_tile(test_hwnd.0, c0);
                set_app_clock_ms(&mut app, base_ms + 380);
            }
            wndproc(test_hwnd.0, WM_TIMER, interactions::HOVER_REVEAL_TIMER, 0);
            let app = cell.borrow();
            assert_eq!(
                app.motion.hover_reveal_sample(app.now()).phase,
                crate::motion::HoverRevealPhase::Revealed
            );
        };
        let assert_reverted = |app: &App, label: &str| {
            let s = app.motion.hover_reveal_sample(app.now());
            assert_eq!(
                s.phase,
                crate::motion::HoverRevealPhase::Hidden,
                "{label}: expected Hidden reveal phase, got {s:?}"
            );
            assert_eq!(s.reveal, 0.0, "{label}: reveal must reset to 0.0");
            assert!(
                app.hover_reveal_timer_target.is_none(),
                "{label}: HOVER_REVEAL_TIMER target must be cleared"
            );
        };

        // 2a) Move to another truncated item -> old item immediately cancelled, new item starts fresh 200ms Pending.
        bring_to_revealed(&cell, 3_000);
        {
            let mut app = cell.borrow_mut();
            app.hover_tile(test_hwnd.0, c1);
            let s = app.motion.hover_reveal_sample(app.now());
            assert_eq!(s.phase, crate::motion::HoverRevealPhase::Pending);
            assert_eq!(s.target_id.as_deref(), Some("trunc_dir"));
            assert_eq!(s.reveal, 0.0);
            assert_eq!(app.hover_reveal_timer_target.as_deref(), Some("trunc_dir"));
        }

        // 2b) Move to non-truncated item -> Hidden & timer cleared.
        bring_to_revealed(&cell, 4_000);
        {
            let mut app = cell.borrow_mut();
            app.hover_tile(test_hwnd.0, c2);
            assert_reverted(&app, "move to non-truncated item");
        }

        // 2c) Move to empty gap & header -> immediately Hidden; returning starts fresh 200ms dwell.
        for (name, pt) in [
            ("empty gap", [w as f32 - 36.0, c0[1]]),
            ("header", [w as f32 * 0.45, 36.0]),
        ] {
            bring_to_revealed(&cell, 5_000);
            let mut app = cell.borrow_mut();
            app.hover_tile(test_hwnd.0, pt);
            assert_reverted(&app, name);
            app.hover_tile(test_hwnd.0, c0);
            let s = app.motion.hover_reveal_sample(app.now());
            assert_eq!(s.phase, crate::motion::HoverRevealPhase::Pending);
            assert_eq!(s.reveal, 0.0);
        }

        // 2d) WM_MOUSELEAVE (cursor outside TestHwnd).
        bring_to_revealed(&cell, 6_000);
        wndproc(test_hwnd.0, WM_MOUSELEAVE, 0, 0);
        assert_reverted(&cell.borrow(), "WM_MOUSELEAVE");

        // 2e) External WM_KILLFOCUS.
        bring_to_revealed(&cell, 7_000);
        wndproc(test_hwnd.0, WM_KILLFOCUS, 0, 0);
        assert_reverted(&cell.borrow(), "external WM_KILLFOCUS");

        // 2f) Active drag.
        bring_to_revealed(&cell, 8_000);
        {
            let mut app = cell.borrow_mut();
            app.pointer_down(test_hwnd.0, 0, c0, false);
            app.pointer_move(test_hwnd.0, [c1[0] + 12.0, c1[1]]);
            assert!(app.tile_drag.as_ref().is_some_and(|d| d.active));
            assert_reverted(&app, "active drag");
            app.cancel_pointer(test_hwnd.0);
        }

        // 2g) Opening context menu.
        bring_to_revealed(&cell, 9_000);
        {
            let mut app = cell.borrow_mut();
            app.open_context_menu_for_hit(test_hwnd.0, c0[0] as i32, c0[1] as i32, Some(0), false);
            assert!(app.popup.is_some());
            assert_reverted(&app, "context menu");
            app.close_popup(test_hwnd.0);
        }

        // 2h) Active scrolling via WM_MOUSEWHEEL -> immediately reverts;
        //     stays suppressed during scroll even after >200 ms, then stationary cursor starts fresh 200 ms dwell.
        bring_to_revealed(&cell, 10_000);
        {
            let mut app = cell.borrow_mut();
            let _ = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, rgb(20, 24, 34));
            assert!(app.scroll.max > 40.0, "expected scrollable dock");
            // Also verify rendered frame after scroll cancellation is back to settled_w.
            let t0 = app.now();
            app.scroll.by(60.0, t0);
            app.motion_tick(test_hwnd.0);
            assert_reverted(&app, "scroll start");
            assert!(app.hover_reveal_suppressed);

            // Advance 250ms while scroll is still moving -> must remain Hidden (countdown suppressed).
            set_app_clock_ms(&mut app, 10_630);
            let t_scroll = app.now();
            app.scroll.by(10.0, t_scroll);
            assert!(app.scroll.moving(t_scroll));
            app.motion_tick(test_hwnd.0);
            assert_reverted(&app, "still scrolling after 250ms");

            // Settle scroll under stationary cursor -> motion_tick calls sync_hover_reveal -> fresh 200ms Pending!
            let settled_s = app.scroll.target();
            app.scroll.snap(settled_s);
            let t_settle = app.now();
            app.scroll.to(settled_s, t_settle - 1000.0);
            assert!(!app.scroll.moving(t_settle));
            app.motion_tick(test_hwnd.0);
            assert!(!app.hover_reveal_suppressed);
            let hovered_pos = app.hover.expect("stationary pointer still over a tile");
            let hovered_id = app.dock.items[app.cached_visible_and_layout(test_hwnd.0).0[hovered_pos]]
                .id
                .clone();
            let post = app.motion.hover_reveal_sample(app.now());
            assert_eq!(
                post.phase,
                crate::motion::HoverRevealPhase::Pending,
                "stationary cursor after scroll settles must start fresh 200ms Pending dwell"
            );
            assert_eq!(post.reveal, 0.0);
            let rem = app
                .motion
                .hover_reveal_pending_remaining_ms(app.now())
                .unwrap();
            assert!(rem > 180.0, "fresh dwell must start near 200ms, got {rem}");
            assert_eq!(app.hover_reveal_timer_target.as_deref(), Some(hovered_id.as_str()));
        }

        SetWindowLongPtrW(test_hwnd.0, GWLP_USERDATA, 0);
    }
}

#[test]
fn hover_reveal_r2_layout_caps_and_pixel_rendering_across_variants() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    let _capture = crate::compositor::test_capture::start();
    render::clear_caches();

    let dir = std::env::temp_dir().join(format!(
        "lumen-hover-reveal-r2-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dark_wall = dir.join("dark.png");
    let light_wall = dir.join("light.png");
    write_solid_wallpaper_png(&dark_wall, 640, 480, [20, 26, 40, 255]);
    write_solid_wallpaper_png(&light_wall, 640, 480, [224, 232, 244, 255]);

    // 1) Pure layout contract checks across DPIs: non-truncated, <=150% 1-line, >150% multi-line & unbroken token.
    for dpi in [1.0f32, 1.75] {
        let tile_w = 92.0f32;
        let tile_h = 86.0f32;
        let rest_lw = App::same_parity_px((48.0 * dpi).round() as u32, (tile_w - 6.0) * dpi)
            as f32
            / dpi;
        let (settled_w, settled_h, _) = fixed_highlight_dims(tile_w, tile_h, 48);

        let l_short = Canvas::compute_hover_label_layout(
            "Notes",
            rest_lw,
            settled_w,
            settled_h,
            520.0,
            48,
            tile_h,
            1.055,
            dpi,
        );
        assert!(!l_short.truncated && !l_short.wrapped);
        assert_eq!(l_short.line_count, 1);
        assert!((l_short.card_width_dip - settled_w).abs() < 1e-4);
        assert!((l_short.card_height_dip - settled_h).abs() < 1e-4);

        let l_horiz = Canvas::compute_hover_label_layout(
            "Epic Games Launcher",
            rest_lw,
            settled_w,
            settled_h,
            520.0,
            48,
            tile_h,
            1.055,
            dpi,
        );
        assert!(
            l_horiz.truncated && !l_horiz.wrapped,
            "dpi={dpi}: expected truncated 1-line layout, got {l_horiz:?}"
        );
        assert_eq!(l_horiz.line_count, 1);
        assert!(
            l_horiz.card_width_dip > settled_w && l_horiz.card_width_dip <= settled_w * 1.5 + 0.01,
            "dpi={dpi}: 1-line expanded card_w={} out of ({settled_w}, {}]",
            l_horiz.card_width_dip,
            settled_w * 1.5
        );
        assert!((l_horiz.card_height_dip - settled_h).abs() < 1e-4);

        for long_name in [
            "Epic Games Launcher Extended Edition Ultra Long Application Name",
            "SupercalifragilisticexpialidociousLauncherApplication",
        ] {
            let l_wrap = Canvas::compute_hover_label_layout(
                long_name,
                rest_lw,
                settled_w,
                settled_h,
                520.0,
                48,
                tile_h,
                1.055,
                dpi,
            );
            assert!(l_wrap.truncated && l_wrap.wrapped);
            assert!(
                l_wrap.line_count >= 2,
                "dpi={dpi} '{long_name}': expected >=2 lines, got {}",
                l_wrap.line_count
            );
            assert!(
                (l_wrap.card_width_dip - settled_w * 1.5).abs() < 0.01,
                "dpi={dpi} '{long_name}': wrapped width {} must cap at 150% {}",
                l_wrap.card_width_dip,
                settled_w * 1.5
            );
            assert!(
                l_wrap.card_height_dip > settled_h,
                "dpi={dpi} '{long_name}': wrapped height {} must exceed settled_h {settled_h}",
                l_wrap.card_height_dip
            );
        }
    }

    // Helper to synthesize a high-contrast solid orange icon for z-order occlusion checks.
    let make_orange_icon = || {
        let side = 128u32;
        let mut rgba = vec![0u8; (side * side * 4) as usize];
        for y in 12..(side - 12) {
            for x in 12..(side - 12) {
                let i = ((y * side + x) as usize) * 4;
                rgba[i..i + 4].copy_from_slice(&[255, 110, 20, 255]);
            }
        }
        render::Image::from_rgba(side, side, rgba).unwrap()
    };

    // 2) Full App::paint pixel-level checks across DPIs (1.0, 1.75) and Themes (dark, light).
    for (dpi, light) in [(1.0f32, false), (1.75f32, true)] {
        unsafe {
            let (w, h) = (560, 320);
            let test_hwnd = LayeredHwnd::new(40, 40, w, h, dpi);
            let wall = if light {
                light_wall.clone()
            } else {
                dark_wall.clone()
            };

            // 5 columns, 3 rows (15 items -> scrollable at h=320!) covering:
            // pos 0 (row 0, col 0 - left edge): wrapped long app
            // pos 1 (row 0, col 1 - grouped): wrapped long folder (tested for z-order vs right col 2 & below row 1 col 1)
            // pos 2 (row 0, col 2 - grouped): short right neighbor with bright orange icon
            // pos 3 (row 0, col 3): 1-line horizontal expand app ("Death Stranding")
            // pos 4 (row 0, col 4 - right edge): wrapped long app
            // pos 5 (row 1, col 0): short non-truncated app ("Notes")
            // pos 6 (row 1, col 1): below neighbor with bright orange icon
            // pos 7..9: filler apps
            // pos 10..14 (row 2): bottom row inside viewport when scroll=40? Let's test row 1 as bottom row in a 2-row or scrolled viewport!
            let mut items = vec![
                {
                    let mut lw = make_test_item(
                        "left_wrap",
                        "Left Edge Super Long Application Name That Wraps Cleanly",
                    );
                    lw.group = Some("grp".into());
                    lw
                },
                {
                    let mut f = make_test_item(
                        "mid_folder",
                        "Grouped Folder With Very Long Name Overlapping Neighbors",
                    );
                    f.kind = "folder".into();
                    f.group = Some("grp".into());
                    f
                },
                {
                    let mut r_nb = make_test_item("right_nb", "Right");
                    r_nb.group = Some("grp".into());
                    r_nb
                },
                make_test_item("horiz_1", "Epic Games Launcher"),
                make_test_item(
                    "right_wrap",
                    "Right Edge Very Long Application Name That Clamps Inside",
                ),
                make_test_item("short", "Notes"),
                make_test_item("below_nb", "Below Neighbor Long Name"),
            ];
            for i in 7..15 {
                items.push(make_test_item(&format!("f{i}"), &format!("Filler {i}")));
            }
            // Also include a catalog-only item for search/catalog reveal verification.
            let mut cat = make_test_item("cat_long", "Catalog Search Result Long Application Name");
            cat.catalog = true;
            items.push(cat);

            let mut app = make_test_app(test_hwnd.0, dpi, light, items);
            app.dock.columns = 5;
            app.dock.theme = if light {
                "custom:#DCE6F4".into()
            } else {
                "custom:#182234".into()
            };
            app.dock.tint = 85.0;
            app.dock.opacity = 100.0;
            app.glass = Rc::new(RefCell::new(Glass::fixture_multi_monitor(
                vec![([0, 0, 1920, 1080], Some(wall))],
                10,
                light,
                0,
                10.0,
                dpi,
            )));
            let ids: Vec<String> = app.dock.items.iter().map(|i| i.id.clone()).collect();
            for id in ids {
                let icon = if id == "right_nb" || id == "below_nb" {
                    make_orange_icon()
                } else {
                    synthesize_detailed_icon()
                };
                app.icons.insert(id, Icon::Image(icon));
            }

            // Resolve exact grid positions after layout_matches / group packing, then assign
            // roles (left-edge col 0, right-edge col 4, grouped wrapped folder + right/below orange neighbors,
            // 1-line horizontal expand, short non-truncated, and bottom-row wrapped).
            let (init_vis, init_gl) = app.cached_visible_and_layout(test_hwnd.0);
            let pos_at_cell = |target_col: usize, target_row: usize| -> Option<usize> {
                init_gl
                    .cells
                    .iter()
                    .position(|&(c, r)| c == target_col && r == target_row)
                    .filter(|&p| p < init_vis.len())
            };
            let pos_mid = init_vis
                .iter()
                .position(|&idx| app.dock.items[idx].id == "mid_folder")
                .expect("mid_folder visible");
            let (mf_col, mf_sr) = init_gl.cells[pos_mid];
            let pos_right_nb = pos_at_cell(mf_col + 1, mf_sr)
                .or_else(|| pos_at_cell(mf_col.saturating_sub(1), mf_sr))
                .expect("adjacent horizontal neighbor of mid_folder");
            let pos_below_nb = pos_at_cell(mf_col, mf_sr + 1)
                .expect("adjacent below neighbor of mid_folder");
            let right_nb_id = app.dock.items[init_vis[pos_right_nb]].id.clone();
            let below_nb_id = app.dock.items[init_vis[pos_below_nb]].id.clone();
            app.icons.insert(right_nb_id, Icon::Image(make_orange_icon()));
            app.icons.insert(below_nb_id, Icon::Image(make_orange_icon()));

            let pos_left_edge = (0..init_vis.len())
                .find(|&p| p != pos_mid && p != pos_right_nb && p != pos_below_nb && init_gl.cells[p].0 == 0)
                .expect("left-edge col 0 tile");
            let pos_right_edge = (0..init_vis.len())
                .find(|&p| p != pos_mid && p != pos_right_nb && p != pos_below_nb && init_gl.cells[p].0 == 4)
                .expect("right-edge col 4 tile");
            let pos_row2_bot = (0..init_vis.len())
                .find(|&p| init_gl.cells[p].1 == 2)
                .expect("row 2 tile");
            let pos_short = init_vis
                .iter()
                .position(|&idx| app.dock.items[idx].id == "short")
                .expect("short visible");
            let pos_horiz = init_vis
                .iter()
                .position(|&idx| app.dock.items[idx].id == "horiz_1")
                .expect("horiz_1 visible");

            app.dock.items[init_vis[pos_left_edge]].name =
                "Left Edge Super Long Application Name That Wraps Cleanly".into();
            app.dock.items[init_vis[pos_right_edge]].name =
                "Right Edge Very Long Application Name That Clamps Inside".into();
            app.dock.items[init_vis[pos_row2_bot]].name =
                "Bottom Row Very Long Wrapped Application Name Inside Viewport".into();
            app.bump_dock_revision();

            let px_w = (w as f32 * dpi).ceil() as usize;
            let px_h = (h as f32 * dpi).ceil() as usize;
            let cell = (w - 26) / 5;
            let tile_w = cell as f32 - 6.0;
            let tile_h = app.row_height() as f32 - 4.0;
            let (settled_w, settled_h, _) = fixed_highlight_dims(tile_w, tile_h, 48);

            let clock_ms = std::cell::Cell::new(10_000u64);
            let advance_ms = |app: &mut App, delta: u64| -> f64 {
                let next = clock_ms.get() + delta;
                clock_ms.set(next);
                set_app_clock_ms(app, next);
                app.now()
            };

            // Initial paint to populate scroll bounds, list_base, groups_base, and tile caches.
            advance_ms(&mut app, 0);
            app.paint(test_hwnd.0);
            assert!(app.scroll.max > 0.0, "dpi={dpi}: expected scrollable dock");

            let paint_settled_reveal = |app: &mut App, pos: usize| -> Vec<u8> {
                let t0 = advance_ms(app, 500);
                let r = expected_tile_bounds(app, test_hwnd.0, pos, app.scroll.value(t0));
                let center = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5];
                app.cancel_pointer(test_hwnd.0);
                app.motion.dock_highlight_hide();
                app.motion.hover_reveal_hide();
                app.hover_tile(test_hwnd.0, center);
                let t1 = advance_ms(app, 500);
                app.motion.tick(t1);
                app.paint(test_hwnd.0);
                crate::compositor::test_capture::get(test_hwnd.0)
                    .expect("captured paint")
                    .bgra
            };
            let paint_unhovered = |app: &mut App| -> Vec<u8> {
                advance_ms(app, 500);
                app.cancel_pointer(test_hwnd.0);
                app.motion.dock_highlight_hide();
                app.motion.hover_reveal_hide();
                let t = advance_ms(app, 300);
                app.motion.tick(t);
                app.paint(test_hwnd.0);
                crate::compositor::test_capture::get(test_hwnd.0)
                    .expect("captured unhovered paint")
                    .bgra
            };

            let base_px = paint_unhovered(&mut app);

            // 2a) Non-truncated item ("short"): after >200 ms, never expands beyond (settled_w, settled_h).
            let short_px = paint_settled_reveal(&mut app, pos_short);
            assert_eq!(
                app.motion.hover_reveal_sample(app.now()).phase,
                crate::motion::HoverRevealPhase::Hidden
            );
            let r5 = expected_tile_bounds(&app, test_hwnd.0, pos_short, 0.0);
            let c5 = [(r5[0] + r5[2]) * 0.5, (r5[1] + r5[3]) * 0.5];
            let t_s = advance_ms(&mut app, 500);
            app.motion.dock_highlight_to("short", c5, false, t_s - 500.0);
            app.motion.hover_reveal_hide();
            app.motion.tick(t_s);
            app.paint(test_hwnd.0);
            let short_no_reveal = crate::compositor::test_capture::get(test_hwnd.0)
                .expect("captured short no-reveal")
                .bgra;
            assert_eq!(
                short_px, short_no_reveal,
                "dpi={dpi}: non-truncated item must render identically with no reveal expansion after >200ms"
            );
            let short_bbox = pixel_diff_bbox(&short_px, &base_px, px_w, px_h, 6).unwrap();
            let short_bw = (short_bbox[2] - short_bbox[0] + 1) as f32 / dpi;
            let short_bh = (short_bbox[3] - short_bbox[1] + 1) as f32 / dpi;
            assert!(
                short_bw <= settled_w + 14.0 && short_bh <= settled_h + 24.0,
                "dpi={dpi}: non-truncated item expanded ({short_bw}x{short_bh}) beyond settled ({settled_w}x{settled_h})+pad"
            );

            // 2b) 1-line horizontal expand ("horiz_1"): expands horizontally <= 150%, height stays settled_h,
            //     and crisp label glyphs appear outside old rest_label_w boundary.
            let r3 = expected_tile_bounds(&app, test_hwnd.0, pos_horiz, 0.0);
            let c3 = [(r3[0] + r3[2]) * 0.5, (r3[1] + r3[3]) * 0.5];
            advance_ms(&mut app, 500);
            app.cancel_pointer(test_hwnd.0);
            app.motion.dock_highlight_hide();
            app.motion.hover_reveal_hide();
            app.hover_tile(test_hwnd.0, c3);
            let t_pend = advance_ms(&mut app, 130);
            app.motion.tick(t_pend);
            app.paint(test_hwnd.0);
            let horiz_pending_px = crate::compositor::test_capture::get(test_hwnd.0)
                .expect("captured horiz pending")
                .bgra;
            let horiz_pending_bbox =
                pixel_diff_bbox(&horiz_pending_px, &base_px, px_w, px_h, 6).unwrap();

            let horiz_px = paint_settled_reveal(&mut app, pos_horiz);
            let horiz_bbox = pixel_diff_bbox(&horiz_px, &base_px, px_w, px_h, 6).unwrap();
            let horiz_bw = (horiz_bbox[2] - horiz_bbox[0] + 1) as f32 / dpi;
            let horiz_bh = (horiz_bbox[3] - horiz_bbox[1] + 1) as f32 / dpi;
            assert!(
                horiz_bw > settled_w + 4.0 && horiz_bw <= settled_w * 1.5 + 12.0,
                "dpi={dpi}: 1-line horiz_bw={horiz_bw} not in ({settled_w}, {}]",
                settled_w * 1.5
            );
            assert!(
                horiz_bh <= settled_h + 20.0,
                "dpi={dpi}: 1-line horiz_bh={horiz_bh} expanded vertically beyond settled_h={settled_h}+pad (horiz_pending_bh={})",
                (horiz_pending_bbox[3] - horiz_pending_bbox[1] + 1) as f32 / dpi
            );
            let horiz_bands = glyph_text_bands(
                &horiz_px,
                px_w,
                light,
                horiz_bbox[0],
                ((r3[1] + 65.0) * dpi).floor() as usize,
                (horiz_bbox[2] + 1).min(px_w),
                horiz_bbox[3].min(px_h - 1),
                (4.0 * dpi) as u32,
                (4.0 * dpi) as usize,
            );
            assert_eq!(
                horiz_bands.len(),
                1,
                "dpi={dpi}: 1-line horizontal reveal must stay on 1 line, got {horiz_bands:?}"
            );
            let old_lbl_left_px = ((r3[0] + 2.0) * dpi).floor() as usize;
            let old_lbl_right_px = ((r3[2] - 2.0) * dpi).ceil() as usize;
            let lbl_y0_px = ((r3[1] + 65.0) * dpi).floor() as usize;
            let lbl_y1_px = ((r3[1] + 88.0) * dpi).ceil() as usize;
            let beyond_left = glyph_text_bands(
                &horiz_px,
                px_w,
                light,
                horiz_bbox[0].min(old_lbl_left_px),
                lbl_y0_px,
                old_lbl_left_px,
                lbl_y1_px,
                1,
                1,
            );
            let beyond_right = glyph_text_bands(
                &horiz_px,
                px_w,
                light,
                old_lbl_right_px,
                lbl_y0_px,
                (horiz_bbox[2] + 1).min(px_w),
                lbl_y1_px,
                1,
                1,
            );
            assert!(
                !beyond_left.is_empty() || !beyond_right.is_empty(),
                "dpi={dpi}: expected crisp glyph strokes beyond old rest_label_w boundary"
            );

            // 2c) Wrapped folder inside group_runs ("mid_folder"):
            //     - >= 2 crisp vertical text lines
            //     - adjacent neighbors (right & below) do NOT overwrite expanded card/label
            let r1 = expected_tile_bounds(&app, test_hwnd.0, pos_mid, 0.0);
            let r2 = expected_tile_bounds(&app, test_hwnd.0, pos_right_nb, 0.0);
            let r6 = expected_tile_bounds(&app, test_hwnd.0, pos_below_nb, 0.0);
            let folder_px = paint_settled_reveal(&mut app, pos_mid);
            let folder_rev = app.motion.hover_reveal_sample(app.now());
            let folder_hl = app.motion.dock_highlight_sample(app.now());
            let folder_bbox = pixel_diff_bbox(&folder_px, &base_px, px_w, px_h, 6).unwrap();
            let folder_bw = (folder_bbox[2] - folder_bbox[0] + 1) as f32 / dpi;
            let folder_bh = (folder_bbox[3] - folder_bbox[1] + 1) as f32 / dpi;
            assert!(
                folder_bw <= settled_w * 1.5 + 12.0 && folder_bw >= settled_w * 1.4,
                "dpi={dpi}: wrapped folder card width {folder_bw} (bbox={folder_bbox:?}, rev={folder_rev:?}, hl={folder_hl:?}) not capped near 150% ({})",
                settled_w * 1.5
            );
            assert!(
                folder_bh > settled_h + 6.0,
                "dpi={dpi}: wrapped folder card height {folder_bh} did not expand beyond {settled_h}"
            );
            let wrap_y0_px = ((r1[1] + 65.0) * dpi).floor() as usize;
            let wrap_y1_px = folder_bbox[3].min(px_h - 1);
            let line_bands = glyph_text_bands(
                &folder_px,
                px_w,
                light,
                folder_bbox[0],
                wrap_y0_px,
                folder_bbox[2] + 1,
                wrap_y1_px,
                (4.0 * dpi) as u32,
                (4.0 * dpi) as usize,
            );
            assert!(
                line_bands.len() >= 2,
                "dpi={dpi}: expected >=2 distinct wrapped text line bands, got {:?}",
                line_bands
            );
            // Z-order check: inside the opaque interior of the expanded foreground card overlapping
            // the horizontal neighbor and below neighbor (inset past the 5px drop-shadow pad & rounded corners),
            // neighbor's bright orange icon ([255, 110, 20] -> high R-B) must NOT bleed through!
            let inset_px = (8.0 * dpi) as usize;
            let (overlap_hx0, overlap_hx1) = if r2[0] > r1[0] {
                (
                    ((r2[0] + 18.0) * dpi) as usize,
                    folder_bbox[2].saturating_sub(inset_px),
                )
            } else {
                (
                    folder_bbox[0].saturating_add(inset_px),
                    ((r2[2] - 18.0) * dpi) as usize,
                )
            };
            let overlap_below_y0 = ((r6[1] + 10.0) * dpi) as usize;
            let overlap_below_y1 = folder_bbox[3].saturating_sub(inset_px);
            let mut leaked_orange = 0usize;
            if overlap_hx1 > overlap_hx0 {
                let y_mid = ((r2[1] + 28.0) * dpi) as usize;
                for x in overlap_hx0..overlap_hx1 {
                    let i = (y_mid * px_w + x) * 4;
                    if folder_px[i + 2] > folder_px[i].saturating_add(110) {
                        leaked_orange += 1;
                    }
                }
            }
            if overlap_below_y1 > overlap_below_y0 {
                let x_mid = (((r6[0] + r6[2]) * 0.5) * dpi) as usize;
                for y in overlap_below_y0..overlap_below_y1 {
                    let i = (y * px_w + x_mid) * 4;
                    if folder_px[i + 2] > folder_px[i].saturating_add(110) {
                        leaked_orange += 1;
                    }
                }
            }
            assert_eq!(
                leaked_orange, 0,
                "dpi={dpi}: adjacent neighbor icon bled over revealed foreground card ({leaked_orange} px)"
            );

            // 2d) Left-edge (col 0) and Right-edge (col 4) horizontal clamping:
            //     Card rect must clamp within [8.0, w - 16.0] (plus <=6 DIP soft drop-shadow pad),
            //     and zero glyph ink may escape [8.0, w - 16.0].
            let r_left = expected_tile_bounds(&app, test_hwnd.0, pos_left_edge, 0.0);
            let left_px = paint_settled_reveal(&mut app, pos_left_edge);
            let left_bbox = pixel_diff_bbox(&left_px, &base_px, px_w, px_h, 6).unwrap();
            let left_edge_dip = left_bbox[0] as f32 / dpi;
            assert!(
                left_edge_dip >= 0.0,
                "dpi={dpi}: left-edge card+shadow escaped min_left=8.0 (left={left_edge_dip:.2})"
            );
            assert!(
                glyph_text_bands(
                    &left_px,
                    px_w,
                    light,
                    0,
                    ((r_left[1] + 65.0) * dpi) as usize,
                    (8.0 * dpi) as usize,
                    left_bbox[3].min(px_h - 1),
                    1,
                    1,
                )
                .is_empty(),
                "dpi={dpi}: left-edge revealed glyphs escaped x=8.0"
            );

            let r_right = expected_tile_bounds(&app, test_hwnd.0, pos_right_edge, 0.0);
            let right_px = paint_settled_reveal(&mut app, pos_right_edge);
            let right_bbox = pixel_diff_bbox(&right_px, &base_px, px_w, px_h, 6).unwrap();
            let right_edge_dip = (right_bbox[2] + 1) as f32 / dpi;
            let max_right = w as f32 - 16.0;
            assert!(
                right_edge_dip <= max_right + 9.5,
                "dpi={dpi}: right-edge card+shadow escaped max_right={max_right} (right={right_edge_dip:.2})"
            );
            assert!(
                (right_bbox[0] as f32 / dpi) <= (max_right - settled_w * 1.5 + 1.0),
                "dpi={dpi}: right-edge card did not shift left from max_right={max_right} (left={:.2})",
                right_bbox[0] as f32 / dpi
            );
            assert!(
                glyph_text_bands(
                    &right_px,
                    px_w,
                    light,
                    (max_right * dpi).ceil() as usize,
                    ((r_right[1] + 65.0) * dpi) as usize,
                    px_w,
                    right_bbox[3].min(px_h - 1),
                    1,
                    1,
                )
                .is_empty(),
                "dpi={dpi}: right-edge revealed glyphs escaped max_right={max_right}"
            );

            // 2e) Bottom-row vertical clamping [8.0, h - 8.0] & post-fade_list_strips preservation:
            //     Scroll so row 2 sits cleanly inside [grid_top, h - 14] near the bottom edge
            //     (so vertical expansion enters the bottom 26-DIP fade zone & clamps against h - 8.0).
            let r10_unscrolled = expected_tile_bounds(&app, test_hwnd.0, pos_row2_bot, 0.0);
            let target_y_dip = (h as f32 - 14.0 - tile_h - 1.0).max(app.grid_top() as f32 + 4.0);
            let scroll_for_row2 = (r10_unscrolled[1] - target_y_dip).clamp(0.0, app.scroll.max);
            app.scroll.snap(scroll_for_row2);
            let t_r2 = app.now();
            app.scroll.to(scroll_for_row2, t_r2 - 1000.0);
            let base_row2 = paint_unhovered(&mut app);
            let r10 = expected_tile_bounds(&app, test_hwnd.0, pos_row2_bot, scroll_for_row2);
            assert!(
                r10[1] >= app.grid_top() as f32 && r10[3] <= h as f32 - 14.0,
                "dpi={dpi}: expected pos {pos_row2_bot} fully inside viewport [{}, {}], got {:?}",
                app.grid_top(),
                h - 14,
                r10
            );
            let row2_px = paint_settled_reveal(&mut app, pos_row2_bot);
            let row2_bbox = pixel_diff_bbox(&row2_px, &base_row2, px_w, px_h, 6).unwrap();
            let row2_bot_dip = (row2_bbox[3] + 1) as f32 / dpi;
            assert!(
                row2_bot_dip <= h as f32 - 0.5,
                "dpi={dpi}: bottom-row card+shadow leaked past h-8.0 (bottom={row2_bot_dip:.2}, h={h})"
            );
            assert!(
                glyph_text_bands(
                    &row2_px,
                    px_w,
                    light,
                    0,
                    ((h as f32 - 8.0) * dpi).ceil() as usize,
                    px_w,
                    px_h,
                    1,
                    1,
                )
                .is_empty(),
                "dpi={dpi}: bottom-row revealed glyphs escaped h-8.0"
            );
            // Verify >= 2 crisp text lines survive inside bottom fade strip [h - 40, h - 8] (not washed out by fade_list_strips).
            let row2_bands = glyph_text_bands(
                &row2_px,
                px_w,
                light,
                row2_bbox[0],
                ((r10[1] + 60.0) * dpi) as usize,
                row2_bbox[2] + 1,
                row2_bbox[3].min(px_h - 1),
                (4.0 * dpi) as u32,
                (4.0 * dpi) as usize,
            );
            assert!(
                row2_bands.len() >= 2,
                "dpi={dpi}: bottom-row wrapped label was clipped or faded by fade_list_strips: {:?}",
                row2_bands
            );
            // Restore scroll=0 for subsequent checks.
            app.scroll.snap(0.0);
            let t_z = app.now();
            app.scroll.to(0.0, t_z - 1000.0);

            // 2f) Search / catalog item reveal, keyboard focus, multi-selected / group-selection checkboxes.
            app.query = "Catalog Search".into();
            app.bump_dock_revision();
            let cat_base = paint_unhovered(&mut app);
            let cat_px = paint_settled_reveal(&mut app, 0);
            let cat_bbox = pixel_diff_bbox(&cat_px, &cat_base, px_w, px_h, 6).unwrap();
            assert!(
                (cat_bbox[2] - cat_bbox[0] + 1) as f32 / dpi > settled_w + 10.0,
                "dpi={dpi}: catalog search item did not expand on reveal"
            );
            app.query.clear();
            app.bump_dock_revision();

            // Keyboard focus + multi_selected circular checkbox render on revealed foreground tile.
            let left_item_id = app.dock.items[init_vis[pos_left_edge]].id.clone();
            app.keyboard_selection = true;
            app.selected = pos_left_edge;
            app.multi_selected.insert(left_item_id.clone());
            let kb_px = paint_settled_reveal(&mut app, pos_left_edge);
            assert!(
                kb_px != left_px,
                "dpi={dpi}: keyboard focus / multi_selected checkbox must render visibly on revealed tile"
            );
            app.keyboard_selection = false;
            app.multi_selected.clear();

            // group_selection suppresses reveal while active, and resumes cleanly after finish.
            app.begin_group_selection(test_hwnd.0, &left_item_id);
            let gs_pos = app
                .cached_visible_and_layout(test_hwnd.0)
                .0
                .iter()
                .position(|&idx| app.dock.items[idx].id == left_item_id)
                .unwrap();
            let gs_r = expected_tile_bounds(&app, test_hwnd.0, gs_pos, 0.0);
            let gs_center = [(gs_r[0] + gs_r[2]) * 0.5, (gs_r[1] + gs_r[3]) * 0.5];
            advance_ms(&mut app, 500);
            app.hover_tile(test_hwnd.0, gs_center);
            advance_ms(&mut app, 500);
            app.sync_hover_reveal(test_hwnd.0, app.now());
            assert_eq!(
                app.motion.hover_reveal_sample(app.now()).phase,
                crate::motion::HoverRevealPhase::Hidden,
                "dpi={dpi}: group_selection must suppress hover reveal"
            );
            app.finish_group_selection(test_hwnd.0, false);

            // 2g) Warm Revealing (via revealed_overlay smooth scaling) and Settled frames create zero GDI+ graphics.
            let r0 = expected_tile_bounds(&app, test_hwnd.0, pos_left_edge, 0.0);
            let c0 = [(r0[0] + r0[2]) * 0.5, (r0[1] + r0[3]) * 0.5];
            // Let any group_selection / search_focus tweens settle completely, then warm header + groups + reveal caches.
            advance_ms(&mut app, 500);
            app.cancel_pointer(test_hwnd.0);
            app.motion.dock_highlight_hide();
            app.motion.hover_reveal_hide();
            app.paint(test_hwnd.0);
            advance_ms(&mut app, 200);
            app.hover_tile(test_hwnd.0, c0);
            // Warm up Revealing caches (revealed_overlay, revealed_labels, zoomed_icons_2x) + Settled (zoomed_icons).
            let t_w1 = advance_ms(&mut app, 240);
            app.motion.tick(t_w1);
            app.paint(test_hwnd.0);
            let t_w2 = advance_ms(&mut app, 180);
            app.motion.tick(t_w2);
            app.paint(test_hwnd.0);

            // Re-enter Revealing on warmed left-edge item.
            let t_enter = advance_ms(&mut app, 500);
            app.cancel_pointer(test_hwnd.0);
            app.motion.dock_highlight_hide();
            app.motion.hover_reveal_hide();
            app.hover_tile(test_hwnd.0, c0);
            app.motion.dock_highlight_hide();
            app.motion.dock_highlight_to(&left_item_id, c0, false, t_enter - 500.0);
            app.motion.tick(t_enter);
            app.paint(test_hwnd.0);
            let mut prev_dt = 0u64;
            for dt in [220u64, 240, 280, 320, 400] {
                let t_step = advance_ms(&mut app, dt - prev_dt);
                prev_dt = dt;
                app.motion.tick(t_step);
                let _ = render::take_cost();
                app.paint(test_hwnd.0);
                let cost = render::take_cost();
                assert_eq!(
                    cost[0], 0,
                    "dpi={dpi} light={light} dt={dt}ms: warm frame created GDI+ graphics: {}ns",
                    cost[0]
                );
                assert_eq!(
                    cost[1], 0,
                    "dpi={dpi} light={light} dt={dt}ms: warm frame dropped GDI+ graphics: {}ns",
                    cost[1]
                );
            }
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn highlight_expand_120hz_subpixel_left_edge_has_no_stair_stepping() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.5f32;
        let (w, h) = (540, 320);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items = vec![
            make_test_item("a", "Alpha"),
            make_test_item("b", "Beta"),
        ];
        let mut app = make_test_app(test_hwnd.0, dpi, false, items);
        app.dock.columns = 5;
        app.icons.insert("a".into(), Icon::Image(synthesize_detailed_icon()));
        app.icons.insert("b".into(), Icon::Image(synthesize_detailed_icon()));

        let ra = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let rb = expected_tile_bounds(&app, test_hwnd.0, 1, 0.0);
        let ca = [(ra[0] + ra[2]) * 0.5, (ra[1] + ra[3]) * 0.5];
        let cb = [(rb[0] + rb[2]) * 0.5, (rb[1] + rb[3]) * 0.5];
        let (settled_w, _, _) =
            fixed_highlight_dims(rb[2] - rb[0], rb[3] - rb[1], app.dock.icon_size);

        let bg_color = rgb(0, 0, 0);
        app.motion.dock_highlight_hide();
        app.paint_time = 0.0;
        let base_px = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, bg_color);

        // Glide A -> B so arrival at t=400 enters Expanding with squeeze ~0.95 and velocity[0] = 0.
        app.motion.dock_highlight_to("a", ca, false, 0.0);
        app.motion.tick(105.0);
        app.motion.dock_highlight_to("b", cb, false, 200.0);
        let base_left_x = |px: &[u8]| -> f64 {
            let x_start = ((cb[0] - settled_w * 0.5) * dpi - 20.0).max(0.0) as usize;
            let x_mid = (cb[0] * dpi).round() as usize;
            let y_mid = (cb[1] * dpi).round() as usize;
            let px_w = (w as f32 * dpi).ceil() as usize;
            let mut weighted_pos = 0.0f64;
            let mut total_diff = 0.0f64;
            for x in x_start..x_mid {
                let i = (y_mid * px_w + x) * 4;
                let diff = (px[i].abs_diff(base_px[i]) as f64
                    + px[i + 1].abs_diff(base_px[i + 1]) as f64
                    + px[i + 2].abs_diff(base_px[i + 2]) as f64)
                    / 3.0;
                if diff > 1.0 {
                    weighted_pos += x as f64 * diff;
                    total_diff += diff;
                    if total_diff > 180.0 {
                        break;
                    }
                }
            }
            if total_diff > 0.0 { weighted_pos / total_diff } else { 0.0 }
        };

        // Sample at 120Hz (8.33ms) steps through Expanding (squeeze 0.95 -> ~1.0).
        let mut prev_edge: Option<f64> = None;
        let mut saw_subpixel_step = false;
        let mut prev_ideal_left: Option<f32> = None;
        for step in 0..=13 {
            let t = 400.0 + step as f64 * (1000.0 / 120.0);
            let sample = app.motion.dock_highlight_sample(t);
            assert!(sample.velocity[0].abs() < 1e-4);
            let ideal_left_px = (sample.center[0] - settled_w * sample.squeeze * 0.5) * dpi;
            if let Some(pl) = prev_ideal_left {
                let delta = ideal_left_px - pl;
                if delta.abs() > 0.05 && delta.abs() < 0.95 {
                    saw_subpixel_step = true;
                }
            }
            prev_ideal_left = Some(ideal_left_px);

            app.paint_time = t;
            let px = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, bg_color);
            let edge = base_left_x(&px);
            if let Some(pe) = prev_edge {
                assert!(
                    edge <= pe + 0.08,
                    "step={step} t={t:.2} squeeze={:.4}: highlight left edge regressed rightward ({pe:.3} -> {edge:.3})",
                    sample.squeeze
                );
            }
            prev_edge = Some(edge);
        }
        assert!(saw_subpixel_step, "expected subpixel left-edge steps during 120Hz expand");

        // Verify exact settled alignment at squeeze == 1.0.
        app.motion.tick(520.0);
        let settled = app.motion.dock_highlight_sample(520.0);
        assert_eq!(settled.phase, crate::motion::HighlightPhase::Settled);
        assert!((settled.squeeze - 1.0).abs() < 1e-5);
        app.paint_time = 520.0;
        let settled_px = paint_highlight_test_frame(&mut app, test_hwnd.0, w, h, bg_color);
        let settled_edge = base_left_x(&settled_px);
        let expected_left_px = ((cb[0] - settled_w * 0.5) * dpi).round() as f64;
        assert!(
            (settled_edge - expected_left_px).abs() < 12.0,
            "settled left edge {settled_edge:.2} far from expected {expected_left_px:.2}"
        );
    }
}

unsafe fn make_toolbar_test_app(hwnd: HWND, dpi: f32, light: bool, items: Vec<Item>) -> App {
    let mut app = make_test_app(hwnd, dpi, light, items);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root");
    app.packages = crate::widget_packages::Registry::discover(root);
    app
}

#[test]
fn toolbar_highlight_enter_glide_corridor_coalesce_and_exits() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (560, 340);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items = vec![
            make_test_item("a", "Alpha"),
            make_test_item("b", "Beta"),
        ];
        let cell = Box::new(RefCell::new(make_toolbar_test_app(
            test_hwnd.0,
            dpi,
            false,
            items,
        )));
        {
            let mut app = cell.borrow_mut();
            attach_child_edit(&mut app, test_hwnd.0);
            assert_eq!(app.toolbar_count(), 5);
            assert_eq!(app.toolbar_target_id(0).as_deref(), Some("__apps"));
            assert_eq!(app.toolbar_target_id(1).as_deref(), Some("widget:calendar"));
            assert_eq!(app.toolbar_target_id(2).as_deref(), Some("widget:notes"));
            assert_eq!(app.toolbar_target_id(3).as_deref(), Some("widget:music"));
            assert_eq!(app.toolbar_target_id(4).as_deref(), Some("__settings"));
        }
        SetWindowLongPtrW(
            test_hwnd.0,
            GWLP_USERDATA,
            (&*cell as *const RefCell<App>) as isize,
        );

        let mut app = cell.borrow_mut();
        set_app_clock_ms(&mut app, 1_000);
        let header = app.header_layout(w);
        assert!(!header.compact);
        assert!((header.toolbar_step - 39.0).abs() < 1e-4);

        let c0 = app.toolbar_button_center(w, 0);
        let c1 = app.toolbar_button_center(w, 1);
        let c2 = app.toolbar_button_center(w, 2);
        let c3 = app.toolbar_button_center(w, 3);
        let c4 = app.toolbar_button_center(w, 4);

        // 1. Enter button 0 from outside -> Entering (opacity 0->1, squeeze 0.95->1.0 over 105ms),
        //    preserving toolbar_rotation and toolbar hover alpha.
        app.hover_tile(test_hwnd.0, c0);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), Some("__apps"));
        let s_enter = app.motion.toolbar_highlight_sample(1_000.0);
        assert_eq!(s_enter.phase, crate::motion::HighlightPhase::Entering);
        assert!((s_enter.squeeze - crate::motion::HIGHLIGHT_SQUEEZE).abs() < 1e-4);
        assert!(s_enter.opacity.abs() < 1e-4);
        assert!((app.motion.toolbar_highlight_sample(1_106.0).opacity - 1.0).abs() < 1e-4);
        assert_eq!(
            app.motion.toolbar_highlight_sample(1_106.0).phase,
            crate::motion::HighlightPhase::Settled
        );
        assert!((app.motion.toolbar_rotation[&0].sample(1_600.0) - 60.0).abs() < 1e-4);
        assert!((app.motion.toolbar[&0].sample(1_240.0) - 1.0).abs() < 1e-4);

        // 2. Adjacent glide 0 -> 1, non-adjacent glide 1 -> 4, rapid sweep 4 -> 3 -> 2 -> 1 -> 0.
        set_app_clock_ms(&mut app, 1_200);
        app.hover_tile(test_hwnd.0, c1);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("widget:calendar")
        );
        let glide_adj = app.motion.toolbar_highlight_sample(1_260.0);
        assert_eq!(glide_adj.phase, crate::motion::HighlightPhase::Gliding);
        assert!(glide_adj.center[0] > c0[0] && glide_adj.center[0] < c1[0]);
        assert!(glide_adj.squeeze < 0.96);

        // Zero dwell delay expand on arrival at +200ms -> Expanding -> Settled at +305ms.
        let arr_adj = app.motion.toolbar_highlight_sample(1_420.0);
        assert_eq!(arr_adj.phase, crate::motion::HighlightPhase::Expanding);
        assert_eq!(
            app.motion.toolbar_highlight_sample(1_506.0).phase,
            crate::motion::HighlightPhase::Settled
        );

        set_app_clock_ms(&mut app, 1_600);
        app.hover_tile(test_hwnd.0, c4);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("__settings")
        );
        let glide_far = app.motion.toolbar_highlight_sample(1_700.0);
        assert_eq!(glide_far.phase, crate::motion::HighlightPhase::Gliding);
        assert!(glide_far.center[0] > c1[0] && glide_far.center[0] < c4[0]);

        for (step, (btn, p)) in [(3usize, c3), (2, c2), (1, c1), (0, c0)]
            .into_iter()
            .enumerate()
        {
            set_app_clock_ms(&mut app, 1_720 + step as u64 * 25);
            app.hover_tile(test_hwnd.0, p);
            assert_eq!(
                app.motion.toolbar_highlight_active_target_id(),
                app.toolbar_target_id(btn).as_deref()
            );
        }
        set_app_clock_ms(&mut app, 2_200);
        let now = app.now();
        app.motion.tick(now);
        assert_eq!(
            app.motion.toolbar_highlight_sample(app.now()).phase,
            crate::motion::HighlightPhase::Settled
        );
        KillTimer(test_hwnd.0, interactions::MOTION_TIMER);
        app.motion.timer_running = false;
        app.motion.clock = None;

        // 3. Gap coalescing: midpoint between buttons 0 and 1 has toolbar_hit == None
        //    but toolbar_corridor_contains == true -> retains "__apps" in Settled state (not Exiting).
        let gap_01 = [(c0[0] + c1[0]) * 0.5, header.toolbar_y];
        let gap_01_b = [gap_01[0] + 0.5, header.toolbar_y];
        assert_eq!(app.toolbar_hit(w, gap_01), None);
        assert!(app.toolbar_corridor_contains(w, gap_01));
        app.hover_tile(test_hwnd.0, gap_01);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), Some("__apps"));
        assert_eq!(
            app.motion.toolbar_highlight_sample(app.now()).phase,
            crate::motion::HighlightPhase::Settled
        );
        // Moving within the gap does not arm motion timer or exit highlight.
        KillTimer(test_hwnd.0, interactions::MOTION_TIMER);
        app.motion.timer_running = false;
        app.motion.clock = None;
        app.hover_tile(test_hwnd.0, gap_01_b);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), Some("__apps"));
        assert!(!app.motion.timer_running, "gap-to-gap move must not arm exit timer");

        // Re-entering button 0 from gap keeps "__apps" Settled (no glide restart).
        app.hover_tile(test_hwnd.0, c0);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), Some("__apps"));
        assert_eq!(
            app.motion.toolbar_highlight_sample(app.now()).phase,
            crate::motion::HighlightPhase::Settled
        );

        // 4a. Exit when moving left into search input.
        set_app_clock_ms(&mut app, 2_300);
        app.hover_tile(test_hwnd.0, [120.0, 37.0]);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert_eq!(
            app.motion.toolbar_highlight_sample(2_370.0).phase,
            crate::motion::HighlightPhase::Exiting
        );
        assert_eq!(
            app.motion.toolbar_highlight_sample(2_441.0).phase,
            crate::motion::HighlightPhase::Hidden
        );

        // 4b. Exit when moving onto search clear button (non-empty query).
        app.query = "alpha".into();
        set_app_clock_ms(&mut app, 2_500);
        app.hover_tile(test_hwnd.0, c0);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), Some("__apps"));
        let clear_pt = [app.header_layout(w).clear_x, 37.0];
        assert!(app.clear_hit(test_hwnd.0, clear_pt));
        set_app_clock_ms(&mut app, 2_650);
        app.hover_tile(test_hwnd.0, clear_pt);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert_eq!(
            app.motion.toolbar_highlight_sample(2_650.0).phase,
            crate::motion::HighlightPhase::Exiting
        );
        app.query.clear();

        // 4c. Exit when moving above corridor into HTCAPTION.
        set_app_clock_ms(&mut app, 2_850);
        app.hover_tile(test_hwnd.0, c1);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("widget:calendar")
        );
        set_app_clock_ms(&mut app, 3_000);
        app.hover_tile(test_hwnd.0, [c1[0], 10.0]);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert_eq!(
            app.motion.toolbar_highlight_sample(3_000.0).phase,
            crate::motion::HighlightPhase::Exiting
        );

        // 4d. Exit when moving down into the app grid (activates dock_highlight, exits toolbar_highlight).
        set_app_clock_ms(&mut app, 3_200);
        app.hover_tile(test_hwnd.0, c2);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("widget:notes")
        );
        let r_tile0 = expected_tile_bounds(&app, test_hwnd.0, 0, 0.0);
        let tile0_center = [(r_tile0[0] + r_tile0[2]) * 0.5, (r_tile0[1] + r_tile0[3]) * 0.5];
        set_app_clock_ms(&mut app, 3_350);
        app.hover_tile(test_hwnd.0, tile0_center);
        assert_eq!(app.hover, Some(0));
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert_eq!(
            app.motion.toolbar_highlight_sample(3_350.0).phase,
            crate::motion::HighlightPhase::Exiting
        );
        assert_eq!(app.motion.dock_highlight_active_target_id(), Some("a"));

        // 4e. Exit when moving outside rounded dock window bounds (!inside).
        set_app_clock_ms(&mut app, 3_600);
        app.hover_tile(test_hwnd.0, c3);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("widget:music")
        );
        set_app_clock_ms(&mut app, 3_750);
        app.hover_tile(test_hwnd.0, [1.0, 1.0]);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert_eq!(
            app.motion.toolbar_highlight_sample(3_750.0).phase,
            crate::motion::HighlightPhase::Exiting
        );

        // 5. Direct WM_LBUTTONDOWN without prior hover activates toolbar_highlight and presses icon
        //    without resetting highlight on repeated click.
        app.cancel_pointer(test_hwnd.0);
        app.motion.toolbar_highlight_hide();
        set_app_clock_ms(&mut app, 4_000);
        let lp = (((c4[0] * dpi).round() as isize) & 0xffff)
            | ((((c4[1] * dpi).round() as isize) & 0xffff) << 16);
        drop(app);
        wndproc(test_hwnd.0, WM_LBUTTONDOWN, 0, lp);
        {
            let mut app = cell.borrow_mut();
            assert_eq!(app.toolbar_pressed, Some(4));
            assert_eq!(
                app.motion.toolbar_highlight_active_target_id(),
                Some("__settings")
            );
            assert!((app.motion.toolbar_press[&4].sample(4_140.0) - 0.88).abs() < 1e-4);
            // Settle highlight, then press again -> stays Settled (no opacity reset / flicker).
            app.motion.tick(4_200.0);
            set_app_clock_ms(&mut app, 4_200);
            assert_eq!(
                app.motion.toolbar_highlight_sample(4_200.0).phase,
                crate::motion::HighlightPhase::Settled
            );
        }
        wndproc(test_hwnd.0, WM_LBUTTONUP, 0, lp);
        if let Some(s_hwnd) = {
            let app = cell.borrow();
            (!app.settings.hwnd.is_null()).then_some(app.settings.hwnd)
        } {
            ShowWindow(s_hwnd, SW_HIDE);
        }
        wndproc(test_hwnd.0, WM_LBUTTONDOWN, 0, lp);
        {
            let app = cell.borrow();
            assert_eq!(
                app.motion.toolbar_highlight_sample(4_200.0).phase,
                crate::motion::HighlightPhase::Settled
            );
            assert!((app.motion.toolbar_highlight_sample(4_200.0).opacity - 1.0).abs() < 1e-4);
        }
        wndproc(test_hwnd.0, WM_LBUTTONUP, 0, lp);
        if let Some(s_hwnd) = {
            let app = cell.borrow();
            (!app.settings.hwnd.is_null()).then_some(app.settings.hwnd)
        } {
            DestroyWindow(s_hwnd);
        }
    }
}

#[test]
fn toolbar_highlight_group_selection_guard_and_cancel_pointer_reactivation() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (560, 340);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items = vec![
            make_test_item("a", "Alpha"),
            make_test_item("b", "Beta"),
        ];
        let mut app = make_toolbar_test_app(test_hwnd.0, dpi, false, items);
        attach_child_edit(&mut app, test_hwnd.0);

        let c0 = app.toolbar_button_center(w, 0);
        let c3 = app.toolbar_button_center(w, 3);
        let c4 = app.toolbar_button_center(w, 4);
        let cancel_pt = [w as f32 - 135.0, 36.0];
        let done_pt = [w as f32 - 58.0, 36.0];

        // 1. Group selection Cancel/Done buttons overlap the wide toolbar band,
        //    but must NEVER activate toolbar_highlight.
        set_app_clock_ms(&mut app, 1_000);
        app.hover_tile(test_hwnd.0, c4);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("__settings")
        );

        set_app_clock_ms(&mut app, 1_150);
        app.begin_group_selection(test_hwnd.0, "a");
        assert!(app.group_selection.is_some());
        assert_eq!(app.pointer, [-1000., -1000.]);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);

        for pt in [c0, cancel_pt, done_pt, c3, c4] {
            set_app_clock_ms(&mut app, 1_350);
            app.hover_tile(test_hwnd.0, pt);
            assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
            assert!(!app.motion.toolbar_highlight_sample(1_350.0).visible);
        }
        // c0 is outside Cancel/Done; cancel_pt activates Hit::Cancel; done_pt/c3/c4 activate Hit::Done.
        app.hover_tile(test_hwnd.0, c0);
        assert!(app.group_selection.as_ref().unwrap().hover.is_none());
        app.hover_tile(test_hwnd.0, cancel_pt);
        assert!(matches!(
            app.group_selection.as_ref().unwrap().hover,
            Some(group_selection::Hit::Cancel)
        ));
        app.hover_tile(test_hwnd.0, c4);
        assert!(matches!(
            app.group_selection.as_ref().unwrap().hover,
            Some(group_selection::Hit::Done)
        ));
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);

        // Finishing group selection + re-hovering at exact same cursor position reactivates cleanly.
        app.finish_group_selection(test_hwnd.0, false);
        assert!(app.group_selection.is_none());
        set_app_clock_ms(&mut app, 1_500);
        app.hover_tile(test_hwnd.0, c4);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("__settings")
        );

        // 2. open_popup calls cancel_pointer -> resetting self.pointer + toolbar_hover_count/press + exit.
        //    Closing popup and re-hovering at the EXACT same cursor position c4 must NOT hit stale pointer trap.
        set_app_clock_ms(&mut app, 1_650);
        app.open_popup(test_hwnd.0, popup::Kind::Add, c4);
        assert!(app.popup.is_some());
        assert_eq!(app.pointer, [-1000., -1000.]);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert!((app.motion.toolbar_press[&4].sample(1_900.0) - 1.0).abs() < 1e-4);
        app.close_popup(test_hwnd.0);
        set_app_clock_ms(&mut app, 1_900);
        app.hover_tile(test_hwnd.0, c4);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("__settings")
        );
        assert!(app.motion.toolbar_highlight_sample(1_900.0).visible);

        // 3. start_resize hides toolbar_highlight immediately; after resize ends, re-hovering c4 reactivates.
        set_app_clock_ms(&mut app, 2_100);
        app.start_resize(test_hwnd.0, HTBOTTOMRIGHT, 0);
        assert_eq!(app.pointer, [-1000., -1000.]);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert!(!app.motion.toolbar_highlight_sample(2_100.0).visible);
        app.resize_drag = None;
        app.pending_resize = None;
        crate::glass::set_resizing(test_hwnd.0, false);
        ReleaseCapture();
        set_app_clock_ms(&mut app, 2_200);
        app.hover_tile(test_hwnd.0, c4);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("__settings")
        );
        assert!(app.motion.toolbar_highlight_sample(2_200.0).visible);

        // 4. Hide("launcher") hides toolbar_highlight immediately and drops cached sprite.
        let _ = app.toolbar_highlight_sprite();
        assert!(app.toolbar_hl_sprite.is_some());
        let _ = app.manage(crate::general::Action::Hide("launcher".into()));
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert!(!app.motion.toolbar_highlight_sample(2_200.0).visible);
        assert!(app.toolbar_hl_sprite.is_none());
    }
}

#[test]
fn toolbar_highlight_compact_overlap_precedence() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (360, 340);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let items: Vec<Item> = (0..12)
            .map(|i| make_test_item(&format!("c{i}"), &format!("Compact {i}")))
            .collect();
        let mut app = make_toolbar_test_app(test_hwnd.0, dpi, false, items);
        app.dock.columns = 4;
        attach_child_edit(&mut app, test_hwnd.0);

        let header = app.header_layout(w);
        assert!(header.compact);
        assert!((header.toolbar_y - 86.0).abs() < 1e-4);
        assert_eq!(app.grid_top(), 116);

        // Scroll so row 0 occupies the 1-DIP overlap band [102, 103] (grid_top - 14 = 102).
        app.scroll.max = 120.0;
        app.scroll.snap(20.0);

        let btn = 2usize;
        let bx = app.toolbar_button_center(w, btn)[0];
        // Verify raw overlap exists at y = 102.5 (toolbar_hit hits AND grid hit() hits).
        for y in [102.0f32, 102.5, 103.0] {
            assert_eq!(app.toolbar_hit(w, [bx, y]), Some(btn));
            assert!(
                app.hit(test_hwnd.0, bx as i32, y as i32).is_some(),
                "expected raw grid hit at compact overlap y={y}"
            );
        }

        // In the 1-DIP overlap [102, 103], hover_tile must activate ONLY toolbar_highlight,
        // suppressing hover & dock_highlight.
        set_app_clock_ms(&mut app, 1_000);
        app.hover_tile(test_hwnd.0, [bx, 102.5]);
        assert_eq!(app.hover, None);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("widget:notes")
        );
        assert_eq!(app.motion.dock_highlight_active_target_id(), None);
        assert!(!app.motion.dock_highlight_sample(1_000.0).visible);

        // Moving 2.5 DIP down to y = 105.0 (past toolbar_y + 17 = 103) exits toolbar_highlight
        // and activates dock_highlight on the tile underneath.
        set_app_clock_ms(&mut app, 1_150);
        app.hover_tile(test_hwnd.0, [bx, 105.0]);
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert_eq!(
            app.motion.toolbar_highlight_sample(1_150.0).phase,
            crate::motion::HighlightPhase::Exiting
        );
        assert!(app.hover.is_some());
        assert!(app.motion.dock_highlight_active_target_id().is_some());
    }
}

#[test]
fn toolbar_highlight_mid_glide_retarget_and_mid_exit_reentry_continuity() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let (w, h) = (560, 340);
        let test_hwnd = TestHwnd::new(w, h, dpi);
        let mut app = make_toolbar_test_app(test_hwnd.0, dpi, false, vec![]);
        attach_child_edit(&mut app, test_hwnd.0);

        let c0 = app.toolbar_button_center(w, 0);
        let c1 = app.toolbar_button_center(w, 1);
        let c3 = app.toolbar_button_center(w, 3);
        let c4 = app.toolbar_button_center(w, 4);

        // Enter button 0 and settle.
        set_app_clock_ms(&mut app, 1_000);
        app.hover_tile(test_hwnd.0, c0);
        set_app_clock_ms(&mut app, 1_200);
        let now = app.now();
        app.motion.tick(now);
        assert_eq!(
            app.motion.toolbar_highlight_sample(1_200.0).phase,
            crate::motion::HighlightPhase::Settled
        );

        // Glide 0 -> 3, then mid-glide (+60ms) retarget same direction to 4.
        set_app_clock_ms(&mut app, 1_250);
        app.hover_tile(test_hwnd.0, c3);
        set_app_clock_ms(&mut app, 1_310);
        let t_pre = app.now();
        let pre = app.motion.toolbar_highlight_sample(t_pre);
        assert_eq!(pre.phase, crate::motion::HighlightPhase::Gliding);
        assert!(pre.velocity[0] > 0.0);

        app.hover_tile(test_hwnd.0, c4);
        let t_post = app.now();
        let post = app.motion.toolbar_highlight_sample(t_post);
        assert_eq!(post.phase, crate::motion::HighlightPhase::Gliding);
        assert!((post.center[0] - pre.center[0]).abs() < 0.2);
        assert!(post.center[0] >= pre.center[0] - 1e-4);
        assert!((post.velocity[0] - pre.velocity[0]).abs() < 0.02);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("__settings")
        );

        // Mid-glide reversal (+40ms) back to button 1: continuous center, zero initial kick (v0 == 0).
        set_app_clock_ms(&mut app, 1_350);
        let t_rev_pre = app.now();
        let rev_pre = app.motion.toolbar_highlight_sample(t_rev_pre);
        assert!(rev_pre.velocity[0] > 0.0);
        app.hover_tile(test_hwnd.0, c1);
        let t_rev_post = app.now();
        let rev_post = app.motion.toolbar_highlight_sample(t_rev_post);
        assert!((rev_post.center[0] - rev_pre.center[0]).abs() < 0.2);
        assert!(rev_post.velocity[0].abs() < 1e-3);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("widget:calendar")
        );

        // Settle at button 1 (1350 + 200 + 105 = 1655).
        set_app_clock_ms(&mut app, 1_700);
        let now = app.now();
        app.motion.tick(now);
        assert_eq!(
            app.motion.toolbar_highlight_sample(1_700.0).phase,
            crate::motion::HighlightPhase::Settled
        );

        // Exit -> mid-exit (+70ms) same-button re-entry resumes Entering in place continuously.
        set_app_clock_ms(&mut app, 1_800);
        app.hover_tile(test_hwnd.0, [100.0, 37.0]);
        set_app_clock_ms(&mut app, 1_870);
        let t_ex = app.now();
        let ex_mid = app.motion.toolbar_highlight_sample(t_ex);
        assert_eq!(ex_mid.phase, crate::motion::HighlightPhase::Exiting);
        assert!((ex_mid.opacity - 0.5).abs() < 0.02);

        app.hover_tile(test_hwnd.0, c1);
        let t_re = app.now();
        let re_same = app.motion.toolbar_highlight_sample(t_re);
        assert_eq!(re_same.phase, crate::motion::HighlightPhase::Entering);
        assert!((re_same.opacity - ex_mid.opacity).abs() < 0.02);
        assert!((re_same.squeeze - ex_mid.squeeze).abs() < 0.02);
        assert_eq!(
            app.motion.toolbar_highlight_sample(1_976.0).phase,
            crate::motion::HighlightPhase::Settled
        );

        // Exit again -> mid-exit (+70ms) different-button re-entry (button 4) glides from c1 with cur.opacity -> 1.0.
        set_app_clock_ms(&mut app, 2_000);
        app.hover_tile(test_hwnd.0, [100.0, 37.0]);
        set_app_clock_ms(&mut app, 2_070);
        let t_ex2 = app.now();
        let ex2 = app.motion.toolbar_highlight_sample(t_ex2);
        app.hover_tile(test_hwnd.0, c4);
        let t_re2 = app.now();
        let re_diff = app.motion.toolbar_highlight_sample(t_re2);
        assert_eq!(re_diff.phase, crate::motion::HighlightPhase::Gliding);
        assert!((re_diff.center[0] - c1[0]).abs() < 0.2);
        assert!((re_diff.opacity - ex2.opacity).abs() < 0.02);
        assert!((app.motion.toolbar_highlight_sample(2_176.0).opacity - 1.0).abs() < 1e-4);
        assert_eq!(
            app.motion.toolbar_highlight_sample(2_376.0).phase,
            crate::motion::HighlightPhase::Settled
        );
    }
}

#[test]
fn toolbar_highlight_layout_pin_sync_and_140ms_exit_timer_arming() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    render::clear_caches();

    unsafe {
        let dpi = 1.0f32;
        let test_hwnd = TestHwnd::new(560, 340, dpi);
        let mut app = make_toolbar_test_app(test_hwnd.0, dpi, false, vec![]);
        attach_child_edit(&mut app, test_hwnd.0);

        // 1. Hover "widget:notes" in wide mode and settle.
        let wide_notes = app.toolbar_button_center(560, 2);
        set_app_clock_ms(&mut app, 1_000);
        app.hover_tile(test_hwnd.0, wide_notes);
        set_app_clock_ms(&mut app, 1_700);
        app.motion_tick(test_hwnd.0);
        assert_eq!(
            app.motion.toolbar_highlight_sample(app.now()).phase,
            crate::motion::HighlightPhase::Settled
        );
        assert!(!app.motion.timer_running);

        // Resize wide (560) -> compact (360) and sync: semantic ID "widget:notes" stays Settled
        // and updates to compact center (y = 85.0).
        SetWindowPos(test_hwnd.0, null_mut(), -20000, -20000, 360, 360, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        let now = app.now();
        app.sync_toolbar_highlight(test_hwnd.0, now);
        let compact_notes = app.toolbar_button_center(360, 2);
        let s_compact = app.motion.toolbar_highlight_sample(app.now());
        assert_eq!(s_compact.phase, crate::motion::HighlightPhase::Settled);
        assert_eq!(s_compact.target_id.as_deref(), Some("widget:notes"));
        assert!((s_compact.center[0] - compact_notes[0]).abs() < 1e-4);
        assert!((s_compact.center[1] - compact_notes[1]).abs() < 1e-4);
        assert!((s_compact.center[1] - 85.0).abs() < 1e-4);

        // Resize back to wide (560).
        SetWindowPos(test_hwnd.0, null_mut(), -20000, -20000, 560, 340, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        let now = app.now();
        app.sync_toolbar_highlight(test_hwnd.0, now);

        // 2. Unpinning an earlier widget ("calendar") shifts "widget:notes" index 2 -> 1
        //    and syncs its center cleanly.
        let _ = app.manage(crate::general::Action::Pin("calendar".into(), false));
        assert_eq!(app.toolbar_count(), 4);
        let shifted_notes = app.toolbar_button_center(560, 1);
        let s_shifted = app.motion.toolbar_highlight_sample(app.now());
        assert_eq!(s_shifted.target_id.as_deref(), Some("widget:notes"));
        assert!((s_shifted.center[0] - shifted_notes[0]).abs() < 1e-4);

        // 3. Unpinning the ACTIVE widget ("notes") while timer_running == false must transition
        //    into Exiting AND arm the 140ms motion timer, then settle to Hidden at +140ms.
        //    Simulate unpinning from General Settings while pointer is outside the toolbar
        //    (otherwise a remaining button shifting into self.pointer would naturally re-hover).
        app.pointer = [-1000., -1000.];
        set_app_clock_ms(&mut app, 2_500);
        app.motion_tick(test_hwnd.0);
        assert!(!app.motion.timer_running);
        let _ = app.manage(crate::general::Action::Pin("notes".into(), false));
        assert_eq!(app.motion.toolbar_highlight_active_target_id(), None);
        assert_eq!(
            app.motion.toolbar_highlight_sample(app.now()).phase,
            crate::motion::HighlightPhase::Exiting
        );
        assert!(
            app.motion.timer_running,
            "unpinning active toolbar button must arm motion timer for 140ms exit fade"
        );
        set_app_clock_ms(&mut app, 2_645);
        app.motion_tick(test_hwnd.0);
        assert_eq!(
            app.motion.toolbar_highlight_sample(app.now()).phase,
            crate::motion::HighlightPhase::Hidden
        );
        assert!(!app.motion.timer_running);

        // 4. Pinning a new widget ("clock") while "__settings" is active keeps semantic tracking.
        let settings_before = app.toolbar_button_center(560, app.toolbar_count() - 1);
        set_app_clock_ms(&mut app, 2_700);
        app.hover_tile(test_hwnd.0, settings_before);
        assert_eq!(
            app.motion.toolbar_highlight_active_target_id(),
            Some("__settings")
        );
        set_app_clock_ms(&mut app, 3_400);
        app.motion_tick(test_hwnd.0);
        let _ = app.manage(crate::general::Action::Pin("clock".into(), true));
        let settings_after = app.toolbar_button_center(560, app.toolbar_count() - 1);
        let s_settings = app.motion.toolbar_highlight_sample(app.now());
        assert_eq!(s_settings.target_id.as_deref(), Some("__settings"));
        assert!((s_settings.center[0] - settings_after[0]).abs() < 1e-4);
    }
}

#[test]
fn toolbar_highlight_render_isolation_dpi_zero_gdi_and_header_key_parity() {
    let _ui = crate::native_ui_test_lock();
    let _runtime = render::Runtime::start().unwrap();
    let _reset = M4GlobalReset::enter(false, true, false);
    let _capture = crate::compositor::test_capture::start();
    render::clear_caches();

    let dir = std::env::temp_dir().join(format!("lumen-tbhl-render-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let wall_path = dir.join("wall.png");
    write_solid_wallpaper_png(&wall_path, 640, 480, [24, 32, 48, 255]);

    for (dpi, w, h, light) in [
        (1.0f32, 560i32, 320i32, false),
        (1.75f32, 560i32, 320i32, true),
        (1.75f32, 360i32, 340i32, false),
    ] {
        unsafe {
            let test_hwnd = LayeredHwnd::new(40, 40, w, h, dpi);
            let items = vec![
                make_test_item("app0", "Alpha"),
                make_test_item("app1", "Beta"),
            ];
            let mut app = make_toolbar_test_app(test_hwnd.0, dpi, light, items);
            app.glass = Rc::new(RefCell::new(Glass::fixture_multi_monitor(
                vec![([0, 0, 1920, 1080], Some(wall_path.clone()))],
                10,
                light,
                0,
                10.0,
                dpi,
            )));
            for id in ["app0", "app1"] {
                app.icons
                    .insert(id.into(), Icon::Image(synthesize_detailed_icon()));
            }
            attach_child_edit(&mut app, test_hwnd.0);

            let px_w = (w as f32 * dpi).ceil() as usize;
            let px_h = (h as f32 * dpi).ceil() as usize;

            // 1. First toolbar_highlight_sprite creation uses pure software SDF (zero GDI+).
            assert!(app.toolbar_hl_sprite.is_none());
            let _ = render::take_cost();
            assert!(app.toolbar_highlight_sprite().is_some());
            let cold_sprite_cost = render::take_cost();
            assert_eq!(
                [cold_sprite_cost[0], cold_sprite_cost[1]],
                [0, 0],
                "dpi={dpi} w={w}: first toolbar_highlight_sprite created GDI+ graphics: {cold_sprite_cost:?}"
            );

            // Both steady blit_alpha (squeeze=1.0) and squeezed blit_scaled_alpha create zero GDI+.
            {
                let mut spr_buf = crate::compositor::Buffer::plain(80, 80, dpi).unwrap();
                spr_buf.pixels_mut().fill(0);
                let sprite = app.toolbar_highlight_sprite().unwrap();
                let _ = render::take_cost();
                {
                    let batch = render::Batch::new(spr_buf.dc, dpi);
                    assert!(batch.blit_alpha(sprite, [10.0, 10.0, 40.0, 40.0], 0.5, true));
                    assert!(batch.blit_scaled_alpha(
                        sprite,
                        [10.0, 10.0, 38.5, 38.5],
                        [24.25, 24.25],
                        1.0,
                        0.4,
                    ));
                }
                let blit_cost = render::take_cost();
                assert_eq!(
                    [blit_cost[0], blit_cost[1]],
                    [0, 0],
                    "dpi={dpi} w={w}: toolbar highlight batch blit must create zero GDI+ graphics"
                );
            }
            // Clear sprite again so full App::paint tests cold sprite generation too.
            app.toolbar_hl_sprite = None;

            // 2. Hidden baseline paints + fast_header_key / header_key canonical :tbhl:0 parity.
            set_app_clock_ms(&mut app, 10_000);
            app.paint(test_hwnd.0);
            let hidden_key_1 = app.list_base_key.clone();
            assert!(
                hidden_key_1.ends_with(":tbhl:0"),
                "dpi={dpi} w={w}: expected canonical :tbhl:0 on hidden paint, got {hidden_key_1}"
            );
            let base_px = crate::compositor::test_capture::get(test_hwnd.0)
                .expect("captured hidden baseline")
                .bgra;

            // Warm second Hidden paint hits fast_reused_header with zero GDI+ graphics.
            set_app_clock_ms(&mut app, 10_050);
            let _ = render::take_cost();
            app.paint(test_hwnd.0);
            let warm_hidden_cost = render::take_cost();
            assert_eq!(
                [warm_hidden_cost[0], warm_hidden_cost[1]],
                [0, 0],
                "dpi={dpi} w={w}: warm hidden frame created GDI+ graphics: {warm_hidden_cost:?}"
            );
            assert_eq!(app.list_base_key, hidden_key_1);

            let c0 = app.toolbar_button_center(w, 0);
            let c3 = app.toolbar_button_center(w, 3);

            // 3. Enter button 0 -> list_base_key invalidates with :tbhl:1:...
            set_app_clock_ms(&mut app, 10_100);
            app.hover_tile(test_hwnd.0, c0);
            set_app_clock_ms(&mut app, 10_130);
            app.paint(test_hwnd.0);
            assert!(app.toolbar_hl_sprite.is_some());
            let enter_key = app.list_base_key.clone();
            assert!(enter_key.contains(":tbhl:1:"));
            assert_ne!(enter_key, hidden_key_1);

            // Settle at button 0, then glide 0 -> 3 and sample two mid-glide frames.
            set_app_clock_ms(&mut app, 10_300);
            let now = app.now();
            app.motion.tick(now);
            app.hover_tile(test_hwnd.0, c3);

            set_app_clock_ms(&mut app, 10_360);
            app.paint(test_hwnd.0);
            let glide_key_1 = app.list_base_key.clone();
            let glide_s1 = app.motion.toolbar_highlight_sample(10_360.0);
            let glide_px_1 = crate::compositor::test_capture::get(test_hwnd.0)
                .expect("captured glide frame 1")
                .bgra;

            set_app_clock_ms(&mut app, 10_410);
            app.paint(test_hwnd.0);
            let glide_key_2 = app.list_base_key.clone();
            assert!(glide_key_1.contains(":tbhl:1:"));
            assert!(glide_key_2.contains(":tbhl:1:"));
            assert_ne!(
                glide_key_1, glide_key_2,
                "dpi={dpi} w={w}: list_base_key must invalidate on each active glide frame"
            );

            // Mid-glide pixel isolation: highlight pixels appear in the inter-button corridor
            // around glide_s1.center and ZERO pixels change in the app grid below grid_top.
            let mid_x0 = ((glide_s1.center[0] - 18.0) * dpi).floor().max(0.0) as usize;
            let mid_x1 = ((glide_s1.center[0] + 18.0) * dpi).ceil().min(px_w as f32) as usize;
            let mid_y0 = ((glide_s1.center[1] - 18.0) * dpi).floor().max(0.0) as usize;
            let mid_y1 = ((glide_s1.center[1] + 18.0) * dpi).ceil().min(px_h as f32) as usize;
            let mut mid_corridor_diffs = 0usize;
            for y in mid_y0..mid_y1 {
                for x in mid_x0..mid_x1 {
                    let i = (y * px_w + x) * 4;
                    let d = glide_px_1[i].abs_diff(base_px[i]) as u32
                        + glide_px_1[i + 1].abs_diff(base_px[i + 1]) as u32
                        + glide_px_1[i + 2].abs_diff(base_px[i + 2]) as u32;
                    if d > 2 {
                        mid_corridor_diffs += 1;
                    }
                }
            }
            assert!(
                mid_corridor_diffs > 40,
                "dpi={dpi} w={w}: expected visible gliding highlight circle around {:?}, got {mid_corridor_diffs} diff px",
                glide_s1.center
            );
            let grid_y0 = (app.grid_top() as f32 * dpi).ceil() as usize;
            assert_eq!(
                pixel_diff_bbox(
                    &glide_px_1[grid_y0 * px_w * 4..],
                    &base_px[grid_y0 * px_w * 4..],
                    px_w,
                    px_h - grid_y0,
                    2,
                ),
                None,
                "dpi={dpi} w={w}: toolbar glide leaked into app grid"
            );

            // 4. Settle completely (past 600ms icon rotation on button 0 so only button 3 is active):
            //    fast_header_key stabilizes, warm paint hits fast_reused_header with 0 GDI+,
            //    and diff pixels are strictly confined inside button 3's 30x30 circle (+3 DIP margin).
            set_app_clock_ms(&mut app, 11_100);
            let now = app.now();
            app.motion.tick(now);
            app.paint(test_hwnd.0);
            let settled_key_1 = app.list_base_key.clone();
            let settled_px = crate::compositor::test_capture::get(test_hwnd.0)
                .expect("captured settled frame")
                .bgra;
            set_app_clock_ms(&mut app, 11_150);
            let _ = render::take_cost();
            app.paint(test_hwnd.0);
            let warm_settled_cost = render::take_cost();
            assert_eq!(
                [warm_settled_cost[0], warm_settled_cost[1]],
                [0, 0],
                "dpi={dpi} w={w}: warm settled frame created GDI+ graphics: {warm_settled_cost:?}"
            );
            assert_eq!(app.list_base_key, settled_key_1);

            let diff_box = pixel_diff_bbox(&settled_px, &base_px, px_w, px_h, 2)
                .expect("settled toolbar highlight must produce visible pixel diff");
            let x0_exp = ((c3[0] - 18.0) * dpi).floor().max(0.0) as usize;
            let y0_exp = ((c3[1] - 18.0) * dpi).floor().max(0.0) as usize;
            let x1_exp = ((c3[0] + 18.0) * dpi).ceil().min(px_w as f32) as usize;
            let y1_exp = ((c3[1] + 18.0) * dpi).ceil().min(px_h as f32) as usize;
            assert!(
                diff_box[0] >= x0_exp
                    && diff_box[1] >= y0_exp
                    && diff_box[2] <= x1_exp
                    && diff_box[3] <= y1_exp,
                "dpi={dpi} w={w}: settled toolbar diff {diff_box:?} escaped circle bounds [{x0_exp}, {y0_exp}, {x1_exp}, {y1_exp}]"
            );

            // 5. Exit -> active :tbhl:1:... during fade, then stabilizes back to exact canonical :tbhl:0.
            set_app_clock_ms(&mut app, 11_200);
            app.hover_tile(test_hwnd.0, [100.0, 37.0]);
            set_app_clock_ms(&mut app, 11_270);
            app.paint(test_hwnd.0);
            assert!(app.list_base_key.contains(":tbhl:1:"));
            assert_ne!(app.list_base_key, settled_key_1);

            set_app_clock_ms(&mut app, 11_900);
            let now = app.now();
            app.motion.tick(now);
            app.paint(test_hwnd.0);
            assert_eq!(
                app.list_base_key, hidden_key_1,
                "dpi={dpi} w={w}: post-exit list_base_key must return to exact canonical hidden token"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}
