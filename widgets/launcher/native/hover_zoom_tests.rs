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
        label_shadows: HashMap::new(),
        labels: HashMap::new(),
        tile_cache: HashMap::new(),
        zoomed_icons: HashMap::new(),
        zoomed_icons_2x: HashMap::new(),
        zoomed_labels: HashMap::new(),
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
