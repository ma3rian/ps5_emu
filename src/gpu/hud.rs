use crate::hle::nid_stats;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static HUD_VISIBLE: AtomicBool = AtomicBool::new(true);
static VSYNC_ENABLED: AtomicBool = AtomicBool::new(true);
static TARGET_FPS_CAP: AtomicU32 = AtomicU32::new(0);
static SAVE_ACTIVITY_UNTIL: Mutex<Option<(Instant, String)>> = Mutex::new(None);

pub fn notify_save_activity(label: &str) {
    if let Ok(mut guard) = SAVE_ACTIVITY_UNTIL.lock() {
        *guard = Some((Instant::now() + Duration::from_secs(2), label.to_string()));
    }
}

pub fn toggle_hud() {
    let prev = HUD_VISIBLE.fetch_xor(true, Ordering::SeqCst);
    println!("[HUD] Telemetry overlay {}", if !prev { "ENABLED" } else { "HIDDEN" });
}

pub fn is_hud_visible() -> bool {
    HUD_VISIBLE.load(Ordering::Relaxed)
}

pub fn set_vsync_flag(enabled: bool) {
    VSYNC_ENABLED.store(enabled, Ordering::SeqCst);
}

pub fn is_vsync_enabled() -> bool {
    VSYNC_ENABLED.load(Ordering::Relaxed)
}

pub fn get_fps_cap() -> u32 {
    TARGET_FPS_CAP.load(Ordering::Relaxed)
}

pub fn set_fps_cap(val: u32) {
    let clamped = if val == 0 { 0 } else { val.clamp(60, 999) };
    TARGET_FPS_CAP.store(clamped, Ordering::SeqCst);
}

pub struct HudMetrics {
    last_frame: Instant,
    fps_smooth: f32,
    frame_ms: f32,
    total_draws: u64,
}

static HUD_METRICS: Mutex<Option<HudMetrics>> = Mutex::new(None);

pub fn record_draw_and_build_vertices(
    screen_w: f32,
    screen_h: f32,
    cached_pipelines: usize,
) -> Vec<f32> {
    let mut guard = HUD_METRICS.lock().unwrap();
    let now = Instant::now();
    let metrics = guard.get_or_insert_with(|| HudMetrics {
        last_frame: now,
        fps_smooth: 60.0,
        frame_ms: 16.6,
        total_draws: 0,
    });

    let dt = now.duration_since(metrics.last_frame).as_secs_f32().max(0.0001);
    metrics.last_frame = now;
    metrics.total_draws += 1;

    let inst_fps = (1.0 / dt).min(999.0);
    metrics.fps_smooth = metrics.fps_smooth * 0.9 + inst_fps * 0.1;
    metrics.frame_ms = metrics.frame_ms * 0.9 + (dt * 1000.0) * 0.1;

    let mut active_toast: Option<String> = None;
    if let Ok(mut toast_guard) = SAVE_ACTIVITY_UNTIL.lock() {
        if let Some((until, ref label)) = *toast_guard {
            if now < until {
                active_toast = Some(label.clone());
            } else {
                *toast_guard = None;
            }
        }
    }

    if !is_hud_visible() && active_toast.is_none() {
        return Vec::new();
    }

    let mut verts: Vec<f32> = Vec::with_capacity(12288 * 8);

    if is_hud_visible() {
        let (resolved, stubbed, db_total) = nid_stats();
        let sync_label = if is_vsync_enabled() { "ON (FIFO)" } else { "OFF (UNCAP)" };

        let lines = [
            "PS5_EMU  VULKAN 1.4  RTX 4080 SUPER".to_string(),
            format!("FPS: {:5.1} ({:4.1} MS)  VSYNC: {}", metrics.fps_smooth, metrics.frame_ms, sync_label),
            format!("PM4 DRAWS: {}   PIPELINES: {}", metrics.total_draws, cached_pipelines),
            format!("NIDS: {} HLE / {} STUB ({} DB)", resolved, stubbed, db_total),
            "F1 HUD  F2 VSYNC  F11 FULL  F12 SHOT  ESC MENU".to_string(),
        ];

        push_rect(&mut verts, screen_w, screen_h, 16.0, 16.0, 520.0, 124.0, [0.02, 0.04, 0.10, 0.84]);
        push_rect(&mut verts, screen_w, screen_h, 16.0, 16.0, 520.0, 3.0, [0.15, 0.65, 1.0, 1.0]);

        for (row_idx, text) in lines.iter().enumerate() {
            let color = match row_idx {
                0 => [0.40, 0.85, 1.0, 1.0],
                1 => [0.30, 0.95, 0.60, 1.0],
                4 => [0.70, 0.80, 0.95, 1.0],
                _ => [0.95, 0.97, 1.0, 1.0],
            };
            draw_ps5_text(&mut verts, screen_w, screen_h, 28.0, 30.0 + (row_idx as f32) * 21.0, 1.45, text, color);
        }
    }

    if let Some(toast) = active_toast {
        let box_w = 370.0;
        let bx = screen_w - box_w - 24.0;
        push_rect(&mut verts, screen_w, screen_h, bx, 20.0, box_w, 44.0, [0.04, 0.08, 0.18, 0.94]);
        push_rect(&mut verts, screen_w, screen_h, bx, 20.0, 5.0, 44.0, [0.25, 0.85, 1.0, 1.0]);
        draw_ps5_text(&mut verts, screen_w, screen_h, bx + 18.0, 34.0, 1.5, &toast, [0.96, 0.99, 1.0, 1.0]);
    }


    verts
}
pub fn build_launcher_ui_vertices(
    _raw_w: f32,
    _raw_h: f32,
    items: &[(String, String)],
    selected_idx: usize,
    scroll_pos: f32,
    play_focused: bool,
    focus_dots: bool,
    menu_open: bool,
    menu_focused: bool,
    menu_idx: usize,
    menu_items: &[(String, String)],
    calib_open: bool,
    calib_idx: usize,
    keymap_open: bool,
    keymap_idx: usize,
    keymap_waiting: bool,
    keymap_nordic: bool,
    keymap_binds: &[(String, String)],
    gear_open: bool,
    gear_focused: bool,
    gear_idx: usize,
    fps_typing: bool,
    fps_buf: &str,
    is_fullscreen: bool,
    audio_enabled: bool,
) -> Vec<f32> {
    let screen_w = 1280.0f32;
    let screen_h = 720.0f32;
    let mut verts: Vec<f32> = Vec::with_capacity(48000 * 8);
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f32()).unwrap_or(0.0);

    let bands = 14;
    for i in 0..bands {
        let f = (i as f32) / (bands as f32);
        let y = f * screen_h;
        let h = (screen_h / (bands as f32)) + 2.0;
        let col = [
            0.015 + f * 0.025,
            0.030 + f * 0.055,
            0.095 + (1.0 - (f - 0.45).abs()) * 0.14,
            1.0,
        ];
        push_rect(&mut verts, screen_w, screen_h, 0.0, y, screen_w, h, col);
    }

    let wave_steps = 48;
    let step_w = screen_w / (wave_steps as f32);
    for s in 0..wave_steps {
        let fx = (s as f32) / (wave_steps as f32);
        let wy = screen_h * 0.44 + (fx * 5.5 + t * 0.9).sin() * 48.0;
        push_rect(&mut verts, screen_w, screen_h, (s as f32) * step_w, wy, step_w + 1.0, 110.0, [0.06, 0.22, 0.48, 0.35]);
        push_rect(&mut verts, screen_w, screen_h, (s as f32) * step_w, wy + 24.0, step_w + 1.0, 4.0, [0.22, 0.68, 1.0, 0.65]);
    }

    for p in 0..26 {
        let pf = p as f32;
        let px = ((pf * 173.0 + t * (14.0 + (p % 5) as f32 * 4.0)) % (screen_w - 40.0)) + 20.0;
        let py = ((pf * 97.0 + (t * 0.6 + pf).sin() * 24.0) % (screen_h - 80.0)).abs() + 40.0;
        let sz = if p % 3 == 0 { 4.0 } else { 2.5 };
        let col = if p % 2 == 0 { [0.95, 0.82, 0.45, 0.85] } else { [0.45, 0.85, 1.0, 0.85] };
        push_rect(&mut verts, screen_w, screen_h, px, py, sz, sz, col);
    }

    push_rect(&mut verts, screen_w, screen_h, 48.0, 28.0, 68.0, 30.0, [0.95, 0.97, 1.0, 1.0]);
    draw_ps5_text(&mut verts, screen_w, screen_h, 58.0, 36.0, 1.7, "PS5", [0.03, 0.07, 0.18, 1.0]);
    draw_ps5_text(&mut verts, screen_w, screen_h, 144.0, 36.0, 1.85, "GAMES", [1.0, 1.0, 1.0, 1.0]);
    push_rect(&mut verts, screen_w, screen_h, 144.0, 60.0, 82.0, 3.0, [0.35, 0.85, 1.0, 1.0]);
    draw_ps5_text(&mut verts, screen_w, screen_h, 256.0, 36.0, 1.85, "HOMEBREW", [0.55, 0.66, 0.82, 1.0]);
    draw_ps5_text(&mut verts, screen_w, screen_h, 405.0, 36.0, 1.85, "VULKAN 1.4", [0.55, 0.66, 0.82, 1.0]);

    let secs = (t as u64) % 86400;
    let hh = (secs / 3600) % 24;
    let mm = (secs / 60) % 60;
    let user_name = crate::hle::net::current_profile_name();
    let clock_str = format!("{}  |  {:02}:{:02}", user_name, hh, mm);
    let clock_x = (screen_w - (clock_str.len() as f32) * 14.0 - 210.0).max(520.0);
    draw_ps5_text(&mut verts, screen_w, screen_h, clock_x, 36.0, 1.65, &clock_str, [0.88, 0.93, 1.0, 1.0]);

    // Gear Settings Icon Button (x: 1094..1136, y: 26..60)
    let gx = screen_w - 186.0;
    let gy = 26.0;
    let gw = 42.0;
    let gh = 34.0;
    let active_gear = gear_open || gear_focused;
    draw_ps5_focus_frame(&mut verts, screen_w, screen_h, gx, gy, gw, gh, active_gear);
    let g_bg = if active_gear { [0.96, 0.98, 1.0, 1.0] } else { [0.10, 0.19, 0.36, 0.94] };
    let g_fg = if active_gear { [0.03, 0.07, 0.18, 1.0] } else { [0.95, 0.98, 1.0, 1.0] };
    push_rect(&mut verts, screen_w, screen_h, gx, gy, gw, gh, g_bg);
    draw_gear_icon(&mut verts, screen_w, screen_h, gx + gw * 0.5, gy + gh * 0.5, g_fg, g_bg);

    // MENU Text Button (x: 1148..1240, y: 26..60)
    let sys_x = screen_w - 132.0;
    let sys_y = 26.0;
    let sys_w = 92.0;
    let sys_h = 34.0;
    let active_menu_btn = menu_open || menu_focused;
    draw_ps5_focus_frame(&mut verts, screen_w, screen_h, sys_x, sys_y, sys_w, sys_h, active_menu_btn);
    let sys_bg = if active_menu_btn { [0.96, 0.98, 1.0, 1.0] } else { [0.10, 0.19, 0.36, 0.94] };
    let sys_fg = if active_menu_btn { [0.03, 0.07, 0.18, 1.0] } else { [0.95, 0.98, 1.0, 1.0] };
    push_rect(&mut verts, screen_w, screen_h, sys_x, sys_y, sys_w, sys_h, sys_bg);
    draw_ps5_text(&mut verts, screen_w, screen_h, sys_x + 14.0, sys_y + 9.0, 1.55, "MENU", sys_fg);

    let base_x = 64.0;
    let base_y = 104.0;
    let sel_size = 216.0;
    let norm_size = 152.0;
    let gap = 22.0;
    let stride = 184.0f32;

    let game_count = items.iter().filter(|(t, _)| !t.starts_with("LOCAL PROFILE") && !t.starts_with("TYPE NAME") && !t.starts_with("SAVEDATA")).count();
    let mut cur_x = base_x - scroll_pos;
    for (idx, (title, meta)) in items.iter().take(game_count).enumerate() {
        let is_sel = idx == selected_idx && !menu_focused && !gear_focused;
        let size = if idx == selected_idx { sel_size } else { norm_size };
        let ty = if idx == selected_idx { base_y } else { base_y + 18.0 };

        if cur_x + size >= 0.0 && cur_x <= 920.0 {
            draw_ps5_focus_frame(&mut verts, screen_w, screen_h, cur_x, ty, size, size, is_sel);
            draw_hd_tile_artwork(&mut verts, screen_w, screen_h, cur_x, ty, size, title, meta, is_sel);
            if meta.contains("RECENT") {
                push_rect(&mut verts, screen_w, screen_h, cur_x + 8.0, ty + 8.0, 86.0, 22.0, [0.15, 0.65, 1.0, 0.95]);
                draw_ps5_text(&mut verts, screen_w, screen_h, cur_x + 15.0, ty + 13.0, 1.2, "RECENT", [1.0, 1.0, 1.0, 1.0]);
            }
        }
        cur_x += size + gap;
    }

    let max_scroll = ((game_count.saturating_sub(3)) as f32 * stride).max(0.0);
    if scroll_pos > 1.0 {
        push_rect(&mut verts, screen_w, screen_h, 12.0, 168.0, 38.0, 68.0, [0.06, 0.14, 0.28, 0.92]);
        draw_ps5_text(&mut verts, screen_w, screen_h, 22.0, 192.0, 2.2, "<", [0.45, 0.88, 1.0, 1.0]);
    }
    if scroll_pos < max_scroll - 1.0 {
        push_rect(&mut verts, screen_w, screen_h, 900.0, 168.0, 38.0, 68.0, [0.06, 0.14, 0.28, 0.92]);
        draw_ps5_text(&mut verts, screen_w, screen_h, 912.0, 192.0, 2.2, ">", [0.45, 0.88, 1.0, 1.0]);
    }

    // Right-Side Stacked System Cards: Profile (Top) & Saves (Bottom)
    push_rect(&mut verts, screen_w, screen_h, 946.0, 100.0, 2.0, 224.0, [0.20, 0.36, 0.62, 0.65]);
    for (idx, (title, meta)) in items.iter().enumerate().skip(game_count) {
        let is_prof = title.starts_with("LOCAL PROFILE") || title.starts_with("TYPE NAME");
        let card_y = if is_prof { 104.0 } else { 220.0 };
        let card_x = 960.0;
        let card_w = 276.0;
        let card_h = 100.0;
        let is_sel = idx == selected_idx && !menu_focused && !gear_focused;
        draw_ps5_focus_frame(&mut verts, screen_w, screen_h, card_x, card_y, card_w, card_h, is_sel);
        push_rect(&mut verts, screen_w, screen_h, card_x, card_y, card_w, card_h, [0.05, 0.10, 0.22, 0.92]);
        push_rect(&mut verts, screen_w, screen_h, card_x, card_y, 6.0, card_h, if is_prof { [0.25, 0.85, 1.0, 1.0] } else { [0.25, 0.95, 0.62, 1.0] });

        let header = if is_prof { "USER PROFILE" } else { "SAVE DATA" };
        let sub = if is_prof { crate::hle::net::current_profile_name() } else { meta.clone() };
        draw_ps5_text(&mut verts, screen_w, screen_h, card_x + 18.0, card_y + 16.0, 1.4, header, [0.55, 0.82, 1.0, 1.0]);
        draw_ps5_text(&mut verts, screen_w, screen_h, card_x + 18.0, card_y + 44.0, 1.85, &sub, [1.0, 1.0, 1.0, 1.0]);
        draw_ps5_text(&mut verts, screen_w, screen_h, card_x + 18.0, card_y + 74.0, 1.15, if is_prof { "[E] RENAME  [ENTER] SWITCH" } else { "[DEL / ENTER] CLEAR" }, [0.65, 0.76, 0.90, 1.0]);
    }

    if let Some((sel_title, sel_meta)) = items.get(selected_idx) {
        let hero_x = 68.0;
        let hero_y = screen_h - 245.0;

        push_rect(&mut verts, screen_w, screen_h, hero_x, hero_y, 76.0, 24.0, [0.92, 0.95, 1.0, 0.95]);
        draw_ps5_text(&mut verts, screen_w, screen_h, hero_x + 12.0, hero_y + 5.0, 1.4, "PS5", [0.03, 0.06, 0.16, 1.0]);
        draw_ps5_text(&mut verts, screen_w, screen_h, hero_x + 92.0, hero_y + 5.0, 1.5, sel_meta, [0.62, 0.85, 1.0, 1.0]);

        draw_ps5_text(&mut verts, screen_w, screen_h, hero_x, hero_y + 38.0, 3.0, sel_title, [1.0, 1.0, 1.0, 1.0]);

        let btn_y = hero_y + 92.0;
        let is_save_mgr = sel_title.contains("SAVEDATA");
        let btn_label = if is_save_mgr { "CLEAR SAVES" } else { "PLAY" };
        let btn_w = if is_save_mgr { 230.0 } else { 190.0 };
        let p_foc = play_focused && !focus_dots && !menu_focused && !gear_focused;
        let dots_focused = focus_dots && !menu_focused && !gear_focused;
        draw_ps5_focus_frame(&mut verts, screen_w, screen_h, hero_x, btn_y, btn_w, 46.0, p_foc);
        push_rect(&mut verts, screen_w, screen_h, hero_x, btn_y, btn_w, 46.0, if p_foc { [0.96, 0.98, 1.0, 1.0] } else { [0.14, 0.22, 0.36, 0.88] });
        draw_ps5_text(&mut verts, screen_w, screen_h, hero_x + 42.0, btn_y + 14.0, 2.0, btn_label, if p_foc { [0.04, 0.08, 0.18, 1.0] } else { [0.95, 0.98, 1.0, 1.0] });

        draw_ps5_focus_frame(&mut verts, screen_w, screen_h, hero_x + btn_w + 18.0, btn_y, 54.0, 46.0, dots_focused);
        push_rect(&mut verts, screen_w, screen_h, hero_x + btn_w + 18.0, btn_y, 54.0, 46.0, if dots_focused { [0.96, 0.98, 1.0, 1.0] } else { [0.14, 0.22, 0.36, 0.88] });
        draw_ps5_text(&mut verts, screen_w, screen_h, hero_x + btn_w + 31.0, btn_y + 14.0, 2.0, "...", if dots_focused { [0.04, 0.08, 0.18, 1.0] } else { [0.95, 0.98, 1.0, 1.0] });
    }

    let bar_y = screen_h - 42.0;
    push_rect(&mut verts, screen_w, screen_h, 0.0, bar_y - 10.0, screen_w, 52.0, [0.02, 0.04, 0.09, 0.78]);
    draw_ps5_text(
        &mut verts,
        screen_w,
        screen_h,
        68.0,
        bar_y + 4.0,
        1.45,
        "[ENTER/CLICK]: PLAY   [ESC / MENU]: SYSTEM OPTIONS & QUIT   [E]: RENAME   [F11]: FULLSCREEN",
        [0.72, 0.84, 0.98, 1.0],
    );

    if gear_open {
        let vsync_on = is_vsync_enabled();
        let fps_cap = get_fps_cap();
        let dx = 690.0;
        let dy = 72.0;
        let dw = 550.0;
        let dh = if vsync_on { 324.0 } else { 422.0 };
        push_rect(&mut verts, screen_w, screen_h, dx - 4.0, dy - 4.0, dw + 8.0, dh + 8.0, [0.25, 0.75, 1.0, 0.75]);
        push_rect(&mut verts, screen_w, screen_h, dx, dy, dw, dh, [0.03, 0.07, 0.16, 0.97]);
        draw_ps5_text(&mut verts, screen_w, screen_h, dx + 24.0, dy + 20.0, 1.85, "QUICK DISPLAY & AUDIO SETTINGS", [0.45, 0.88, 1.0, 1.0]);
        push_rect(&mut verts, screen_w, screen_h, dx + 24.0, dy + 50.0, dw - 48.0, 2.0, [0.22, 0.42, 0.70, 0.80]);

        let rows: [(&str, Option<bool>, String); 4] = [
            ("V-SYNC", Some(vsync_on), String::new()),
            ("TELEMETRY HUD", Some(is_hud_visible()), String::new()),
            ("DISPLAY MODE", None, if is_fullscreen { "FULLSCREEN".to_string() } else { "WINDOWED".to_string() }),
            ("AUDIO", Some(audio_enabled), String::new()),
        ];

        for (i, (lbl, toggle_opt, text_val)) in rows.iter().enumerate() {
            let ry = dy + 66.0 + (i as f32) * 58.0 + if !vsync_on && i > 0 { 96.0 } else { 0.0 };
            let is_sel = i == gear_idx && !fps_typing;
            draw_ps5_focus_frame(&mut verts, screen_w, screen_h, dx + 18.0, ry, dw - 36.0, 46.0, is_sel);
            push_rect(&mut verts, screen_w, screen_h, dx + 18.0, ry, dw - 36.0, 46.0, if is_sel { [0.95, 0.98, 1.0, 1.0] } else { [0.07, 0.13, 0.26, 0.88] });
            let fg = if is_sel { [0.03, 0.07, 0.18, 1.0] } else { [0.95, 0.98, 1.0, 1.0] };
            draw_ps5_text(&mut verts, screen_w, screen_h, dx + 32.0, ry + 14.0, 1.5, lbl, fg);

            if let Some(is_on) = toggle_opt {
                let pill_w = 88.0;
                let pill_h = 30.0;
                let px = dx + dw - 122.0;
                let py = ry + 8.0;
                let pill_col = if *is_on { [0.12, 0.78, 0.36, 1.0] } else { [0.86, 0.20, 0.24, 1.0] };
                let pill_txt = if *is_on { "ON" } else { "OFF" };
                push_rect(&mut verts, screen_w, screen_h, px, py, pill_w, pill_h, pill_col);
                draw_ps5_text(&mut verts, screen_w, screen_h, px + if *is_on { 28.0 } else { 22.0 }, py + 7.0, 1.45, pill_txt, [1.0, 1.0, 1.0, 1.0]);
            } else {
                let vfg = if is_sel { [0.08, 0.35, 0.72, 1.0] } else { [0.45, 0.88, 1.0, 1.0] };
                draw_ps5_text(&mut verts, screen_w, screen_h, dx + dw - 185.0, ry + 14.0, 1.45, text_val, vfg);
            }

            // Expandable FPS Limit Slider + Keyboard Input when V-SYNC is OFF
            if i == 0 && !vsync_on {
                let sy = ry + 54.0;
                let sh = 84.0;
                let sub_focus = gear_idx == 4 || fps_typing;
                draw_ps5_focus_frame(&mut verts, screen_w, screen_h, dx + 28.0, sy, dw - 56.0, sh, sub_focus);
                push_rect(&mut verts, screen_w, screen_h, dx + 28.0, sy, dw - 56.0, sh, [0.05, 0.10, 0.22, 0.96]);

                let cap_str = if fps_typing {
                    format!("TYPE FPS (0=UNCAP): {}_", fps_buf)
                } else if fps_cap == 0 {
                    "MAX FPS LIMIT: UNCAPPED (0)".to_string()
                } else {
                    format!("MAX FPS LIMIT: {} FPS", fps_cap)
                };
                draw_ps5_text(&mut verts, screen_w, screen_h, dx + 42.0, sy + 12.0, 1.35, &cap_str, [0.85, 0.94, 1.0, 1.0]);

                // Slider Track (x: dx+42 .. dx+dw-58, width: 450px, maps 60..999 or 0=rightmost uncapped)
                let tx = dx + 42.0;
                let ty = sy + 46.0;
                let tw = dw - 96.0;
                push_rect(&mut verts, screen_w, screen_h, tx, ty, tw, 10.0, [0.14, 0.24, 0.42, 1.0]);
                let ratio = if fps_cap == 0 {
                    1.0
                } else {
                    ((fps_cap.clamp(60, 999) - 60) as f32 / (999.0 - 60.0)).clamp(0.0, 0.98)
                };
                push_rect(&mut verts, screen_w, screen_h, tx, ty, tw * ratio, 10.0, [0.25, 0.85, 1.0, 1.0]);
                let knob_x = tx + tw * ratio - 8.0;
                push_rect(&mut verts, screen_w, screen_h, knob_x, ty - 6.0, 16.0, 22.0, [0.96, 0.98, 1.0, 1.0]);
                draw_ps5_text(&mut verts, screen_w, screen_h, tx, sy + 64.0, 1.15, "60 FPS", [0.62, 0.76, 0.92, 1.0]);
                draw_ps5_text(&mut verts, screen_w, screen_h, tx + tw - 140.0, sy + 64.0, 1.15, "999 / 0=UNCAP", [0.62, 0.76, 0.92, 1.0]);
            }
        }
    }

    if menu_open {
        let dx = 720.0;
        let dy = 72.0;
        let dw = 520.0;
        let dh = 264.0;
        push_rect(&mut verts, screen_w, screen_h, dx - 4.0, dy - 4.0, dw + 8.0, dh + 8.0, [0.25, 0.75, 1.0, 0.75]);
        push_rect(&mut verts, screen_w, screen_h, dx, dy, dw, dh, [0.03, 0.07, 0.16, 0.97]);
        draw_ps5_text(&mut verts, screen_w, screen_h, dx + 24.0, dy + 20.0, 1.85, "PS5 SYSTEM & EMULATOR OPTIONS", [0.45, 0.88, 1.0, 1.0]);
        push_rect(&mut verts, screen_w, screen_h, dx + 24.0, dy + 50.0, dw - 48.0, 2.0, [0.22, 0.42, 0.70, 0.80]);

        for (i, (opt_label, opt_val)) in menu_items.iter().enumerate() {
            let ry = dy + 66.0 + (i as f32) * 56.0;
            let is_sel = i == menu_idx;
            let is_quit = opt_label.contains("QUIT");
            draw_ps5_focus_frame(&mut verts, screen_w, screen_h, dx + 18.0, ry, dw - 36.0, 46.0, is_sel);
            if is_sel {
                let hi_bg = if is_quit { [0.85, 0.22, 0.28, 0.95] } else { [0.95, 0.98, 1.0, 1.0] };
                push_rect(&mut verts, screen_w, screen_h, dx + 18.0, ry, dw - 36.0, 46.0, hi_bg);
            } else {
                push_rect(&mut verts, screen_w, screen_h, dx + 18.0, ry, dw - 36.0, 46.0, [0.07, 0.13, 0.26, 0.85]);
            }
            let fg = if is_sel && !is_quit {
                [0.03, 0.07, 0.18, 1.0]
            } else if is_quit {
                [1.0, 0.85, 0.85, 1.0]
            } else {
                [0.95, 0.98, 1.0, 1.0]
            };
            let val_fg = if is_sel && !is_quit { [0.08, 0.35, 0.72, 1.0] } else { [0.45, 0.88, 1.0, 1.0] };
            draw_ps5_text(&mut verts, screen_w, screen_h, dx + 32.0, ry + 14.0, 1.5, opt_label, fg);
            draw_ps5_text(&mut verts, screen_w, screen_h, dx + dw - 175.0, ry + 14.0, 1.45, opt_val, val_fg);
        }
    }

    if calib_open {
        let cal = crate::hle::pad::get_calibration_snapshot();
        push_rect(&mut verts, screen_w, screen_h, 0.0, 0.0, screen_w, screen_h, [0.01, 0.03, 0.09, 0.94]);
        push_rect(&mut verts, screen_w, screen_h, 54.0, 38.0, screen_w - 108.0, screen_h - 76.0, [0.04, 0.08, 0.18, 0.98]);
        push_rect(&mut verts, screen_w, screen_h, 54.0, 38.0, screen_w - 108.0, 4.0, [0.25, 0.85, 1.0, 1.0]);

        draw_ps5_text(&mut verts, screen_w, screen_h, 88.0, 62.0, 2.2, "CONTROLLER HUB & LIVE CALIBRATION", [1.0, 1.0, 1.0, 1.0]);
        let dev_line = format!("DEVICE: {}   |   LINK: {}", cal.name, cal.transport);
        draw_ps5_text(&mut verts, screen_w, screen_h, 88.0, 102.0, 1.5, &dev_line, [0.35, 0.92, 0.68, 1.0]);

        // Left & Right Analog Stick Live Visualizer Boxes
        let draw_stick = |v: &mut Vec<f32>, cx: f32, cy: f32, rx: i16, ry: i16, ox: i32, oy: i32, dz_pct: u8, label: &str| {
            let r = 82.0f32;
            push_rect(v, screen_w, screen_h, cx - r, cy - r, r * 2.0, r * 2.0, [0.08, 0.15, 0.30, 0.95]);
            let dz_r = r * (dz_pct as f32 / 100.0);
            push_rect(v, screen_w, screen_h, cx - dz_r, cy - dz_r, dz_r * 2.0, dz_r * 2.0, [0.16, 0.34, 0.58, 0.75]);
            push_rect(v, screen_w, screen_h, cx - r, cy - 1.0, r * 2.0, 2.0, [0.25, 0.45, 0.72, 0.65]);
            push_rect(v, screen_w, screen_h, cx - 1.0, cy - r, 2.0, r * 2.0, [0.25, 0.45, 0.72, 0.65]);

            let raw_px = cx + ((rx as f32) / 32768.0) * (r - 8.0);
            let raw_py = cy + ((ry as f32) / 32768.0) * (r - 8.0);
            push_rect(v, screen_w, screen_h, raw_px - 4.0, raw_py - 4.0, 8.0, 8.0, [0.95, 0.45, 0.35, 0.85]);

            let cal_x = ((rx as i32 - ox).clamp(-32768, 32767) as f32 / 32768.0) * (r - 8.0);
            let cal_y = ((ry as i32 - oy).clamp(-32768, 32767) as f32 / 32768.0) * (r - 8.0);
            push_rect(v, screen_w, screen_h, cx + cal_x - 6.0, cy + cal_y - 6.0, 12.0, 12.0, [0.30, 0.95, 1.0, 1.0]);
            draw_ps5_text(v, screen_w, screen_h, cx - 72.0, cy + r + 14.0, 1.35, label, [0.85, 0.92, 1.0, 1.0]);
        };

        draw_stick(&mut verts, 210.0, 250.0, cal.raw_lx, cal.raw_ly, cal.offset_lx, cal.offset_ly, cal.deadzone_pct, "LEFT STICK (CYAN=CAL)");
        draw_stick(&mut verts, 430.0, 250.0, cal.raw_rx, cal.raw_ry, cal.offset_rx, cal.offset_ry, cal.deadzone_pct, "RIGHT STICK (RED=RAW)");

        // L2 & R2 Trigger Live Bars + Active Buttons
        let l2_fill = ((cal.raw_l2.max(0) as f32) / 32767.0) * 260.0;
        let r2_fill = ((cal.raw_r2.max(0) as f32) / 32767.0) * 260.0;
        draw_ps5_text(&mut verts, screen_w, screen_h, 128.0, 384.0, 1.35, "L2 TRIGGER", [0.75, 0.85, 1.0, 1.0]);
        push_rect(&mut verts, screen_w, screen_h, 250.0, 382.0, 260.0, 18.0, [0.10, 0.18, 0.34, 0.95]);
        push_rect(&mut verts, screen_w, screen_h, 250.0, 382.0, l2_fill, 18.0, [0.25, 0.85, 1.0, 1.0]);

        draw_ps5_text(&mut verts, screen_w, screen_h, 128.0, 416.0, 1.35, "R2 TRIGGER", [0.75, 0.85, 1.0, 1.0]);
        push_rect(&mut verts, screen_w, screen_h, 250.0, 414.0, 260.0, 18.0, [0.10, 0.18, 0.34, 0.95]);
        push_rect(&mut verts, screen_w, screen_h, 250.0, 414.0, r2_fill, 18.0, [0.30, 0.95, 0.65, 1.0]);

        let btn_line = format!("PRESSED: {}", cal.active_buttons);
        draw_ps5_text(&mut verts, screen_w, screen_h, 128.0, 456.0, 1.45, &btn_line, [1.0, 0.92, 0.55, 1.0]);

        // Right-Side Device-Specific Calibration Controls
        let (spec_title, spec_val) = match cal.family {
            crate::hle::pad::ControllerFamily::DualSense => (
                "DUALSENSE LIGHTBAR RGB",
                "PICK BELOW",
            ),
            crate::hle::pad::ControllerFamily::DualShock4 => (
                "DUALSHOCK 4 LIGHTBAR RGB",
                "PICK BELOW",
            ),
            crate::hle::pad::ControllerFamily::Nintendo => (
                "SWITCH A/B & X/Y SWAP",
                match cal.special_mode { 1 => "PS LAYOUT ON", _ => "NATIVE LAYOUT" },
            ),
            crate::hle::pad::ControllerFamily::Xbox => (
                "XBOX IMPULSE RUMBLE",
                match cal.special_mode { 0 => "100% FORCE", 1 => "50% FORCE", _ => "OFF" },
            ),
            _ => (
                "GENERIC HID PROFILE",
                match cal.special_mode { 0 => "STANDARD", 1 => "SENSITIVE", _ => "SMOOTH" },
            ),
        };

        let rows = [
            ("ZERO / CENTER STICKS NOW".to_string(), format!("L:{},{} R:{},{}", cal.offset_lx, cal.offset_ly, cal.offset_rx, cal.offset_ry)),
            ("ANALOG STICK DEADZONE".to_string(), format!("{}%", cal.deadzone_pct)),
            (spec_title.to_string(), spec_val.to_string()),
            ("TEST VIBRATION & LIGHTBAR".to_string(), "PULSE".to_string()),
            ("SAVE & RETURN TO HOME".to_string(), "DONE".to_string()),
        ];

        for (i, (lbl, val)) in rows.iter().enumerate() {
            let rx = 590.0;
            let ry = 162.0 + (i as f32) * 64.0;
            let rw = 600.0;
            let is_sel = i == calib_idx;
            draw_ps5_focus_frame(&mut verts, screen_w, screen_h, rx, ry, rw, 52.0, is_sel);
            push_rect(&mut verts, screen_w, screen_h, rx, ry, rw, 52.0, if is_sel { [0.95, 0.98, 1.0, 1.0] } else { [0.08, 0.15, 0.30, 0.90] });
            let fg = if is_sel { [0.03, 0.07, 0.18, 1.0] } else { [0.95, 0.98, 1.0, 1.0] };
            let vfg = if is_sel { [0.08, 0.38, 0.78, 1.0] } else { [0.40, 0.88, 1.0, 1.0] };
            draw_ps5_text(&mut verts, screen_w, screen_h, rx + 20.0, ry + 17.0, 1.5, lbl, fg);
            if i == 2 && (cal.family == crate::hle::pad::ControllerFamily::DualShock4 || cal.family == crate::hle::pad::ControllerFamily::DualSense || cal.family == crate::hle::pad::ControllerFamily::None) {
                let cr = ((cal.custom_rgb >> 16) & 0xFF) as f32 / 255.0;
                let cg = ((cal.custom_rgb >> 8) & 0xFF) as f32 / 255.0;
                let cb = (cal.custom_rgb & 0xFF) as f32 / 255.0;
                push_rect(&mut verts, screen_w, screen_h, rx + rw - 110.0, ry + 12.0, 84.0, 28.0, [cr, cg, cb, 1.0]);
            } else {
                draw_ps5_text(&mut verts, screen_w, screen_h, rx + rw - 190.0, ry + 17.0, 1.45, val, vfg);
            }
        }

        // Continuous Full-Spectrum 2D HSV Color Bar (All 16.7M Colors)
        let hex_str = format!("FULL SPECTRUM RGB PICKER (CLICK / DRAG):  #{:06X}", cal.custom_rgb);
        draw_ps5_text(&mut verts, screen_w, screen_h, 590.0, 494.0, 1.3, &hex_str, [0.75, 0.88, 1.0, 1.0]);
        let spec_x = 590.0f32;
        let spec_y = 516.0f32;
        let spec_w = 600.0f32;
        let spec_h = 46.0f32;
        push_rect(&mut verts, screen_w, screen_h, spec_x - 2.0, spec_y - 2.0, spec_w + 4.0, spec_h + 4.0, [0.85, 0.92, 1.0, 0.90]);
        let cols = 60;
        let rows_s = 6;
        let cw = spec_w / (cols as f32);
        let ch = spec_h / (rows_s as f32);
        for ry in 0..rows_s {
            let vf = (ry as f32 + 0.5) / (rows_s as f32);
            for cx in 0..cols {
                let uf = (cx as f32 + 0.5) / (cols as f32);
                let rgb = if uf > 0.92 {
                    let b = 1.0 - vf;
                    [b, b, b, 1.0]
                } else {
                    let hue = (uf / 0.92) * 360.0;
                    let sat = if vf < 0.35 { 0.35 + (vf / 0.35) * 0.65 } else { 1.0 };
                    let val = if vf > 0.65 { 1.0 - ((vf - 0.65) / 0.35) * 0.65 } else { 1.0 };
                    let packed = crate::hle::pad::hsv_to_rgb(hue, sat, val);
                    [
                        ((packed >> 16) & 0xFF) as f32 / 255.0,
                        ((packed >> 8) & 0xFF) as f32 / 255.0,
                        (packed & 0xFF) as f32 / 255.0,
                        1.0,
                    ]
                };
                push_rect(&mut verts, screen_w, screen_h, spec_x + (cx as f32) * cw, spec_y + (ry as f32) * ch, cw + 0.6, ch + 0.6, rgb);
            }
        }

        draw_ps5_text(&mut verts, screen_w, screen_h, 88.0, screen_h - 68.0, 1.4, "SUPPORTS USB & BLUETOOTH: DUALSENSE, DUALSHOCK 4, XBOX, SWITCH PRO, 8BITDO & HID", [0.65, 0.80, 0.96, 1.0]);
    }

    if keymap_open {
        push_rect(&mut verts, screen_w, screen_h, 0.0, 0.0, screen_w, screen_h, [0.01, 0.03, 0.09, 0.95]);
        push_rect(&mut verts, screen_w, screen_h, 54.0, 38.0, screen_w - 108.0, screen_h - 76.0, [0.04, 0.08, 0.18, 0.98]);
        push_rect(&mut verts, screen_w, screen_h, 54.0, 38.0, screen_w - 108.0, 4.0, [0.25, 0.85, 1.0, 1.0]);

        draw_ps5_text(&mut verts, screen_w, screen_h, 88.0, 62.0, 2.2, "KEYBOARD KEYMAP & LAYOUT CONFIGURATOR", [1.0, 1.0, 1.0, 1.0]);
        let layout_str = if keymap_nordic {
            "ACTIVE LAYOUT: NORDIC QWERTY (SE / NO / DK / FI - ISO)"
        } else {
            "ACTIVE LAYOUT: US STANDARD QWERTY (ANSI)"
        };
        draw_ps5_text(&mut verts, screen_w, screen_h, 88.0, 102.0, 1.5, layout_str, [0.35, 0.92, 0.68, 1.0]);

        let row1: [&str; 11] = if keymap_nordic { ["Q","W","E","R","T","Y","U","I","O","P","AA"] } else { ["Q","W","E","R","T","Y","U","I","O","P","["] };
        let row2: [&str; 11] = if keymap_nordic { ["A","S","D","F","G","H","J","K","L","OE","AE"] } else { ["A","S","D","F","G","H","J","K","L",";","'"] };
        let row3: [&str; 9] = ["Z","X","C","V","B","N","M",",","."];

        for (i, k) in row1.iter().enumerate() {
            let kx = 88.0 + (i as f32) * 44.0;
            let bound = keymap_binds.iter().any(|(_, b)| b == k);
            push_rect(&mut verts, screen_w, screen_h, kx, 160.0, 38.0, 42.0, if bound { [0.16, 0.48, 0.88, 0.95] } else { [0.09, 0.16, 0.30, 0.90] });
            draw_ps5_text(&mut verts, screen_w, screen_h, kx + 9.0, 174.0, 1.25, k, [0.95, 0.98, 1.0, 1.0]);
        }
        for (i, k) in row2.iter().enumerate() {
            let kx = 98.0 + (i as f32) * 44.0;
            let bound = keymap_binds.iter().any(|(_, b)| b == k);
            push_rect(&mut verts, screen_w, screen_h, kx, 210.0, 38.0, 42.0, if bound { [0.16, 0.48, 0.88, 0.95] } else { [0.09, 0.16, 0.30, 0.90] });
            draw_ps5_text(&mut verts, screen_w, screen_h, kx + 9.0, 224.0, 1.25, k, [0.95, 0.98, 1.0, 1.0]);
        }
        for (i, k) in row3.iter().enumerate() {
            let kx = 114.0 + (i as f32) * 44.0;
            let bound = keymap_binds.iter().any(|(_, b)| b == k);
            push_rect(&mut verts, screen_w, screen_h, kx, 260.0, 38.0, 42.0, if bound { [0.16, 0.48, 0.88, 0.95] } else { [0.09, 0.16, 0.30, 0.90] });
            draw_ps5_text(&mut verts, screen_w, screen_h, kx + 9.0, 274.0, 1.25, k, [0.95, 0.98, 1.0, 1.0]);
        }
        let sp_bound = keymap_binds.iter().any(|(_, b)| b == "SPACE");
        push_rect(&mut verts, screen_w, screen_h, 160.0, 312.0, 260.0, 38.0, if sp_bound { [0.16, 0.48, 0.88, 0.95] } else { [0.09, 0.16, 0.30, 0.90] });
        draw_ps5_text(&mut verts, screen_w, screen_h, 255.0, 324.0, 1.25, "SPACE", [0.95, 0.98, 1.0, 1.0]);
        draw_ps5_text(&mut verts, screen_w, screen_h, 88.0, 384.0, 1.35, "BLUE KEYS = ASSIGNED TO PS5 BUTTONS", [0.55, 0.84, 1.0, 1.0]);
        draw_ps5_text(&mut verts, screen_w, screen_h, 88.0, 412.0, 1.35, "SELECT A ROW ON RIGHT & PRESS ENTER TO REBIND", [0.75, 0.86, 0.98, 1.0]);

        let mut rows: Vec<(String, String)> = Vec::new();
        rows.push(("KEYBOARD LAYOUT".to_string(), if keymap_nordic { "NORDIC QWERTY".to_string() } else { "US ANSI QWERTY".to_string() }));
        for (btn_lbl, key_lbl) in keymap_binds.iter() {
            rows.push((btn_lbl.clone(), key_lbl.clone()));
        }
        rows.push(("RESET TO DEFAULTS".to_string(), "RESTORE".to_string()));
        rows.push(("SAVE & RETURN TO HOME".to_string(), "DONE".to_string()));

        for (i, (lbl, val)) in rows.iter().enumerate() {
            let rx = 600.0;
            let ry = 142.0 + (i as f32) * 44.0;
            let rw = 590.0;
            let is_sel = i == keymap_idx;
            draw_ps5_focus_frame(&mut verts, screen_w, screen_h, rx, ry, rw, 36.0, is_sel);
            push_rect(&mut verts, screen_w, screen_h, rx, ry, rw, 36.0, if is_sel { [0.95, 0.98, 1.0, 1.0] } else { [0.08, 0.15, 0.30, 0.90] });
            let fg = if is_sel { [0.03, 0.07, 0.18, 1.0] } else { [0.95, 0.98, 1.0, 1.0] };
            let disp_val = if is_sel && keymap_waiting && i >= 1 && i <= keymap_binds.len() { "PRESS KEY...".to_string() } else { val.clone() };
            let vfg = if is_sel && keymap_waiting { [0.85, 0.20, 0.25, 1.0] } else if is_sel { [0.08, 0.38, 0.78, 1.0] } else { [0.40, 0.88, 1.0, 1.0] };
            draw_ps5_text(&mut verts, screen_w, screen_h, rx + 18.0, ry + 11.0, 1.35, lbl, fg);
            draw_ps5_text(&mut verts, screen_w, screen_h, rx + rw - 175.0, ry + 11.0, 1.35, &disp_val, vfg);
        }
    }

    verts
}
fn draw_hd_tile_artwork(
    verts: &mut Vec<f32>,
    sw: f32,
    sh: f32,
    x: f32,
    y: f32,
    size: f32,
    title: &str,
    meta: &str,
    is_sel: bool,
) {
    let theme = if title.contains("PROFILE") {
        2
    } else if title.contains("BREAKOUT") {
        1
    } else if title.contains("SAVEDATA") {
        2
    } else if meta.contains("DEMO") {
        3
    } else if title.contains("SUITE") || title.contains("MT") {
        4
    } else {
        5
    };

    let grid = 16;
    let cell = size / (grid as f32);
    let bright = if is_sel { 1.0 } else { 0.78 };

    for gy in 0..grid {
        for gx in 0..grid {
            let u = (gx as f32) / 15.0;
            let v = (gy as f32) / 15.0;
            let mut c = match theme {
                1 => {
                    if gy >= 2 && gy <= 5 && gx >= 2 && gx <= 13 && (gx % 3 != 0) {
                        match gy {
                            2 => [1.0, 0.25, 0.30, 1.0],
                            3 => [1.0, 0.62, 0.18, 1.0],
                            4 => [0.22, 0.90, 0.45, 1.0],
                            _ => [0.25, 0.72, 1.0, 1.0],
                        }
                    } else if gy == 13 && gx >= 5 && gx <= 10 {
                        [1.0, 0.78, 0.22, 1.0]
                    } else if gy == 9 && gx == 8 {
                        [1.0, 1.0, 1.0, 1.0]
                    } else {
                        [0.08 + u * 0.12, 0.05 + v * 0.14, 0.24 + (1.0 - v) * 0.25, 1.0]
                    }
                }
                2 => {
                    let dx = (gx as i32 - 7).abs();
                    let dy = (gy as i32 - 7).abs();
                    if dx <= 4 && dy <= 4 && (dx == 4 || dy == 4 || (dx <= 1 && dy <= 1)) {
                        [0.25, 0.95, 0.62, 1.0]
                    } else {
                        [0.04 + u * 0.06, 0.16 + v * 0.18, 0.22 + (1.0 - u) * 0.16, 1.0]
                    }
                }
                3 => {
                    let wave = (u * 6.0 + v * 4.0).sin() * 0.5 + 0.5;
                    [0.15 + wave * 0.75, 0.25 + (1.0 - u) * 0.65, 0.55 + v * 0.45, 1.0]
                }
                4 => {
                    let dist = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
                    if dist < 0.22 {
                        [0.45, 0.90, 1.0, 1.0]
                    } else if dist < 0.36 {
                        [0.18, 0.52, 0.98, 1.0]
                    } else {
                        [0.05 + u * 0.10, 0.12 + v * 0.16, 0.34 + (1.0 - dist) * 0.25, 1.0]
                    }
                }
                _ => {
                    let diag = ((gx + gy) % 4 == 0) as i32 as f32;
                    [0.08 + u * 0.18 + diag * 0.06, 0.22 + v * 0.32, 0.56 + (1.0 - u) * 0.35, 1.0]
                }
            };
            if gx + gy < 7 {
                c[0] = (c[0] + 0.10).min(1.0);
                c[1] = (c[1] + 0.12).min(1.0);
                c[2] = (c[2] + 0.16).min(1.0);
            }
            c[0] *= bright;
            c[1] *= bright;
            c[2] *= bright;
            push_rect(verts, sw, sh, x + (gx as f32) * cell, y + (gy as f32) * cell, cell + 0.5, cell + 0.5, c);
        }
    }

    let active_user = crate::hle::net::current_profile_name();
    let badge = if meta.contains("EMPTY SLOT") {
        "RECENT"
    } else if title.contains("PROFILE") || title.contains("TYPE NAME") {
        active_user.as_str()
    } else if title.contains("BREAKOUT") {
        "BREAKOUT"
    } else if title.contains("SAVEDATA") {
        "SAVES"
    } else if meta.contains("DEMO") {
        "GPU DEMO"
    } else {
        "PS5 ELF"
    };
    push_rect(verts, sw, sh, x, y + size - 30.0, size, 30.0, [0.02, 0.04, 0.10, 0.82]);
    draw_ps5_text(verts, sw, sh, x + 12.0, y + size - 21.0, 1.35, badge, [0.95, 0.98, 1.0, 1.0]);
}

fn draw_gear_icon(verts: &mut Vec<f32>, sw: f32, sh: f32, cx: f32, cy: f32, col: [f32; 4], hole_col: [f32; 4]) {
    push_rect(verts, sw, sh, cx - 2.5, cy - 11.0, 5.0, 22.0, col);
    push_rect(verts, sw, sh, cx - 11.0, cy - 2.5, 22.0, 5.0, col);
    push_rect(verts, sw, sh, cx - 8.0, cy - 8.0, 16.0, 16.0, col);
    push_rect(verts, sw, sh, cx - 4.0, cy - 4.0, 8.0, 8.0, hole_col);
}

fn draw_ps5_focus_frame(
    verts: &mut Vec<f32>,
    sw: f32,
    sh: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    focused: bool,
) {
    if focused {
        push_rect(verts, sw, sh, x - 7.0, y - 7.0, w + 14.0, h + 14.0, [0.22, 0.68, 1.0, 0.50]);
        push_rect(verts, sw, sh, x - 3.5, y - 3.5, w + 7.0, h + 7.0, [0.96, 0.98, 1.0, 1.0]);
    } else {
        push_rect(verts, sw, sh, x - 2.0, y - 2.0, w + 4.0, h + 4.0, [0.22, 0.34, 0.54, 0.72]);
    }
}

fn push_rect(
    verts: &mut Vec<f32>,
    sw: f32,
    sh: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    col: [f32; 4],
) {
    let x0 = (x / sw) * 2.0 - 1.0;
    let y0 = (y / sh) * 2.0 - 1.0;
    let x1 = ((x + w) / sw) * 2.0 - 1.0;
    let y1 = ((y + h) / sh) * 2.0 - 1.0;
    let z = if verts.is_empty() { 0.008f32 } else { 0.001f32 };

    let pts = [
        [x0, y0], [x1, y0], [x1, y1],
        [x0, y0], [x1, y1], [x0, y1],
    ];
    for p in pts {
        verts.extend_from_slice(&[p[0], p[1], z, 1.0, col[0], col[1], col[2], col[3]]);
    }
}
fn draw_ps5_text(
    verts: &mut Vec<f32>,
    sw: f32,
    sh: f32,
    start_x: f32,
    start_y: f32,
    scale: f32,
    text: &str,
    col: [f32; 4],
) {
    let mut cx = start_x;
    let px_w = scale * 0.82;
    let px_h = scale * 1.18;
    for ch in text.chars() {
        let glyph = glyph_ps5_8x8(ch.to_ascii_uppercase());
        for (ry, row_bits) in glyph.iter().enumerate() {
            for rx in 0..8 {
                if (row_bits >> (7 - rx)) & 1 != 0 {
                    push_rect(
                        verts,
                        sw,
                        sh,
                        cx + (rx as f32) * px_w,
                        start_y + (ry as f32) * px_h,
                        px_w,
                        px_h,
                        col,
                    );
                }
            }
        }
        cx += 8.0 * px_w + 1.8;
    }
}

fn glyph_ps5_8x8(c: char) -> [u8; 8] {
    match c {
        '0' => [0x3C, 0x42, 0x46, 0x4A, 0x52, 0x62, 0x3C, 0x00],
        '1' => [0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        '2' => [0x3C, 0x42, 0x02, 0x1C, 0x20, 0x40, 0x7E, 0x00],
        '3' => [0x3C, 0x42, 0x02, 0x1C, 0x02, 0x42, 0x3C, 0x00],
        '4' => [0x0C, 0x14, 0x24, 0x44, 0x7E, 0x04, 0x04, 0x00],
        '5' => [0x7E, 0x40, 0x7C, 0x02, 0x02, 0x42, 0x3C, 0x00],
        '6' => [0x1C, 0x20, 0x40, 0x7C, 0x42, 0x42, 0x3C, 0x00],
        '7' => [0x7E, 0x02, 0x04, 0x08, 0x10, 0x10, 0x10, 0x00],
        '8' => [0x3C, 0x42, 0x42, 0x3C, 0x42, 0x42, 0x3C, 0x00],
        '9' => [0x3C, 0x42, 0x42, 0x3E, 0x02, 0x04, 0x38, 0x00],
        'A' => [0x18, 0x24, 0x42, 0x42, 0x7E, 0x42, 0x42, 0x00],
        'B' => [0x7C, 0x42, 0x42, 0x7C, 0x42, 0x42, 0x7C, 0x00],
        'C' => [0x3C, 0x42, 0x40, 0x40, 0x40, 0x42, 0x3C, 0x00],
        'D' => [0x78, 0x44, 0x42, 0x42, 0x42, 0x44, 0x78, 0x00],
        'E' => [0x7E, 0x40, 0x40, 0x78, 0x40, 0x40, 0x7E, 0x00],
        'F' => [0x7E, 0x40, 0x40, 0x78, 0x40, 0x40, 0x40, 0x00],
        'G' => [0x3C, 0x42, 0x40, 0x4E, 0x42, 0x42, 0x3E, 0x00],
        'H' => [0x42, 0x42, 0x42, 0x7E, 0x42, 0x42, 0x42, 0x00],
        'I' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'K' => [0x42, 0x44, 0x48, 0x70, 0x48, 0x44, 0x42, 0x00],
        'L' => [0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x7E, 0x00],
        'M' => [0x42, 0x66, 0x5A, 0x42, 0x42, 0x42, 0x42, 0x00],
        'N' => [0x42, 0x62, 0x52, 0x4A, 0x46, 0x42, 0x42, 0x00],
        'O' => [0x3C, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C, 0x00],
        'P' => [0x7C, 0x42, 0x42, 0x7C, 0x40, 0x40, 0x40, 0x00],
        'Q' => [0x3C, 0x42, 0x42, 0x42, 0x4A, 0x44, 0x3A, 0x00],
        'R' => [0x7C, 0x42, 0x42, 0x7C, 0x48, 0x44, 0x42, 0x00],
        'S' => [0x3C, 0x42, 0x40, 0x3C, 0x02, 0x42, 0x3C, 0x00],
        'T' => [0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        'U' => [0x42, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C, 0x00],
        'V' => [0x42, 0x42, 0x42, 0x42, 0x24, 0x24, 0x18, 0x00],
        'W' => [0x42, 0x42, 0x42, 0x42, 0x5A, 0x66, 0x42, 0x00],
        'X' => [0x42, 0x24, 0x18, 0x18, 0x18, 0x24, 0x42, 0x00],
        'Y' => [0x42, 0x24, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        ':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30],
        '/' => [0x04, 0x08, 0x10, 0x10, 0x20, 0x40, 0x00, 0x00],
        '(' => [0x0C, 0x10, 0x20, 0x20, 0x20, 0x10, 0x0C, 0x00],
        ')' => [0x30, 0x08, 0x04, 0x04, 0x04, 0x08, 0x30, 0x00],
        '[' => [0x38, 0x20, 0x20, 0x20, 0x20, 0x20, 0x38, 0x00],
        ']' => [0x1C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x1C, 0x00],
        '<' => [0x08, 0x10, 0x20, 0x40, 0x20, 0x10, 0x08, 0x00],
        '>' => [0x20, 0x10, 0x08, 0x04, 0x08, 0x10, 0x20, 0x00],
        '|' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        _ => [0x00; 8],
    }
}
