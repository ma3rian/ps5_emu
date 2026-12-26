use crate::hle::nid_stats;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static HUD_VISIBLE: AtomicBool = AtomicBool::new(true);
static VSYNC_ENABLED: AtomicBool = AtomicBool::new(true);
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

    let mut verts: Vec<f32> = Vec::with_capacity(8192 * 8);

    if is_hud_visible() {
        let (resolved, stubbed, db_total) = nid_stats();
        let sync_label = if is_vsync_enabled() { "ON (FIFO)" } else { "OFF (UNCAP)" };

        let lines = [
            "PS5_EMU  VULKAN 1.4  RTX 4080 SUPER".to_string(),
            format!("FPS: {:5.1} ({:4.1} MS)  VSYNC: {}", metrics.fps_smooth, metrics.frame_ms, sync_label),
            format!("PM4 DRAWS: {}   PIPELINES: {}", metrics.total_draws, cached_pipelines),
            format!("NIDS: {} HLE / {} STUB ({} DB)", resolved, stubbed, db_total),
            "F1 HUD  F2 VSYNC  F11 FULL  F12 SHOT".to_string(),
        ];

        push_rect(&mut verts, screen_w, screen_h, 16.0, 16.0, 504.0, 124.0, [0.02, 0.04, 0.09, 0.85]);
        push_rect(&mut verts, screen_w, screen_h, 16.0, 16.0, 504.0, 4.0, [0.10, 0.55, 1.0, 1.0]);

        for (row_idx, text) in lines.iter().enumerate() {
            let color = match row_idx {
                0 => [0.35, 0.80, 1.0, 1.0],
                1 => [0.25, 0.95, 0.55, 1.0],
                4 => [0.65, 0.75, 0.90, 1.0],
                _ => [0.92, 0.95, 1.0, 1.0],
            };
            draw_text(
                &mut verts,
                screen_w,
                screen_h,
                28.0,
                30.0 + (row_idx as f32) * 21.0,
                1.5,
                text,
                color,
            );
        }
    }

    if let Some(toast) = active_toast {
        let box_w = 360.0;
        let bx = screen_w - box_w - 20.0;
        push_rect(&mut verts, screen_w, screen_h, bx, 16.0, box_w, 42.0, [0.03, 0.08, 0.16, 0.92]);
        push_rect(&mut verts, screen_w, screen_h, bx, 16.0, 6.0, 42.0, [0.20, 0.95, 0.60, 1.0]);
        draw_text(&mut verts, screen_w, screen_h, bx + 18.0, 30.0, 1.5, &toast, [0.95, 1.0, 0.95, 1.0]);
    }

    verts
}
pub fn build_launcher_ui_vertices(
    screen_w: f32,
    screen_h: f32,
    items: &[(String, String)],
    selected_idx: usize,
) -> Vec<f32> {
    let mut verts: Vec<f32> = Vec::with_capacity(16384 * 8);

    let card_w = (screen_w - 160.0).clamp(640.0, 1080.0);
    let card_x = (screen_w - card_w) * 0.5;
    let card_y = 64.0;
    let card_h = screen_h - 128.0;

    push_rect(&mut verts, screen_w, screen_h, card_x, card_y, card_w, card_h, [0.03, 0.05, 0.11, 0.96]);
    push_rect(&mut verts, screen_w, screen_h, card_x, card_y, card_w, 6.0, [0.12, 0.58, 1.0, 1.0]);

    draw_text(
        &mut verts,
        screen_w,
        screen_h,
        card_x + 32.0,
        card_y + 28.0,
        2.4,
        "PS5_EMU  -  PLAYSTATION 5 SYSTEM LAUNCHER",
        [0.35, 0.82, 1.0, 1.0],
    );
    draw_text(
        &mut verts,
        screen_w,
        screen_h,
        card_x + 32.0,
        card_y + 62.0,
        1.5,
        "VULKAN 1.4 DYNAMIC RENDERING  |  42,997 SONY NIDS  |  RDNA 2 -> SPIR-V",
        [0.62, 0.72, 0.88, 1.0],
    );
    push_rect(&mut verts, screen_w, screen_h, card_x + 32.0, card_y + 88.0, card_w - 64.0, 2.0, [0.15, 0.25, 0.42, 1.0]);

    let list_start_y = card_y + 112.0;
    let row_h = 46.0;
    let max_visible = (((card_h - 190.0) / row_h).floor() as usize).max(1);
    let scroll_offset = if selected_idx >= max_visible {
        selected_idx + 1 - max_visible
    } else {
        0
    };

    for (vis_row, (idx, (title, meta))) in items
        .iter()
        .enumerate()
        .skip(scroll_offset)
        .take(max_visible)
        .enumerate()
    {
        let ry = list_start_y + (vis_row as f32) * row_h;
        let is_sel = idx == selected_idx;

        if is_sel {
            push_rect(&mut verts, screen_w, screen_h, card_x + 28.0, ry, card_w - 56.0, row_h - 6.0, [0.11, 0.36, 0.78, 0.95]);
            push_rect(&mut verts, screen_w, screen_h, card_x + 28.0, ry, 6.0, row_h - 6.0, [0.30, 0.88, 1.0, 1.0]);
        } else {
            push_rect(&mut verts, screen_w, screen_h, card_x + 28.0, ry, card_w - 56.0, row_h - 6.0, [0.06, 0.09, 0.18, 0.85]);
        }

        let label = format!("{}  {}", if is_sel { ">" } else { " " }, title);
        draw_text(
            &mut verts,
            screen_w,
            screen_h,
            card_x + 44.0,
            ry + 12.0,
            1.8,
            &label,
            if is_sel { [1.0, 1.0, 1.0, 1.0] } else { [0.85, 0.90, 0.98, 1.0] },
        );

        let meta_x = card_x + card_w - 220.0;
        draw_text(
            &mut verts,
            screen_w,
            screen_h,
            meta_x,
            ry + 14.0,
            1.5,
            meta,
            if is_sel { [0.55, 0.95, 1.0, 1.0] } else { [0.55, 0.65, 0.80, 1.0] },
        );
    }

    let footer_y = card_y + card_h - 42.0;
    push_rect(&mut verts, screen_w, screen_h, card_x + 32.0, footer_y - 12.0, card_w - 64.0, 2.0, [0.15, 0.25, 0.42, 1.0]);
    draw_text(
        &mut verts,
        screen_w,
        screen_h,
        card_x + 32.0,
        footer_y,
        1.5,
        "UP/DOWN: SELECT   ENTER / CLICK: BOOT TITLE   F11: FULLSCREEN   ESC: QUIT",
        [0.50, 0.85, 0.65, 1.0],
    );

    verts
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
    let layer = (verts.len() / 48) as f32;
    let z = if verts.is_empty() { 0.005f32 } else { 0.001f32 };

    let pts = [
        [x0, y0], [x1, y0], [x1, y1],
        [x0, y0], [x1, y1], [x0, y1],
    ];
    for p in pts {
        verts.extend_from_slice(&[p[0], p[1], z, 1.0, col[0], col[1], col[2], col[3]]);
    }
}

fn draw_text(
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
    for ch in text.chars() {
        let glyph = glyph_8x8(ch.to_ascii_uppercase());
        for (ry, row_bits) in glyph.iter().enumerate() {
            for rx in 0..8 {
                if (row_bits >> (7 - rx)) & 1 != 0 {
                    push_rect(
                        verts,
                        sw,
                        sh,
                        cx + (rx as f32) * scale,
                        start_y + (ry as f32) * scale,
                        scale,
                        scale,
                        col,
                    );
                }
            }
        }
        cx += 8.0 * scale + 1.5;
    }
}

fn glyph_8x8(c: char) -> [u8; 8] {
    match c {
        '0' => [0x3C, 0x66, 0x6E, 0x76, 0x66, 0x66, 0x3C, 0x00],
        '1' => [0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x7E, 0x00],
        '2' => [0x3C, 0x66, 0x06, 0x1C, 0x30, 0x66, 0x7E, 0x00],
        '3' => [0x3C, 0x66, 0x06, 0x1C, 0x06, 0x66, 0x3C, 0x00],
        '4' => [0x0E, 0x1E, 0x36, 0x66, 0x7F, 0x06, 0x0F, 0x00],
        '5' => [0x7E, 0x60, 0x7C, 0x06, 0x06, 0x66, 0x3C, 0x00],
        '6' => [0x1C, 0x30, 0x60, 0x7C, 0x66, 0x66, 0x3C, 0x00],
        '7' => [0x7E, 0x66, 0x0C, 0x18, 0x18, 0x18, 0x18, 0x00],
        '8' => [0x3C, 0x66, 0x66, 0x3C, 0x66, 0x66, 0x3C, 0x00],
        '9' => [0x3C, 0x66, 0x66, 0x3E, 0x06, 0x0C, 0x38, 0x00],
        'A' => [0x18, 0x3C, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x00],
        'B' => [0x7C, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x7C, 0x00],
        'C' => [0x3C, 0x66, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00],
        'D' => [0x78, 0x6C, 0x66, 0x66, 0x66, 0x6C, 0x78, 0x00],
        'E' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x7E, 0x00],
        'F' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x60, 0x00],
        'G' => [0x3C, 0x66, 0x60, 0x6E, 0x66, 0x66, 0x3E, 0x00],
        'H' => [0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x00],
        'I' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'K' => [0x66, 0x6C, 0x78, 0x70, 0x78, 0x6C, 0x66, 0x00],
        'L' => [0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00],
        'M' => [0x63, 0x77, 0x7F, 0x6B, 0x63, 0x63, 0x63, 0x00],
        'N' => [0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66, 0x00],
        'O' => [0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'P' => [0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x00],
        'Q' => [0x3C, 0x66, 0x66, 0x66, 0x6E, 0x3C, 0x06, 0x00],
        'R' => [0x7C, 0x66, 0x66, 0x7C, 0x78, 0x6C, 0x66, 0x00],
        'S' => [0x3C, 0x66, 0x60, 0x3C, 0x06, 0x66, 0x3C, 0x00],
        'T' => [0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        'U' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'V' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'W' => [0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x00],
        'X' => [0x66, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x66, 0x00],
        'Y' => [0x66, 0x66, 0x3C, 0x18, 0x18, 0x18, 0x18, 0x00],
        ':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30],
        '/' => [0x06, 0x0C, 0x18, 0x30, 0x60, 0x40, 0x00, 0x00],
        '(' => [0x0C, 0x18, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00],
        ')' => [0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00],
        '[' => [0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00],
        ']' => [0x3C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x3C, 0x00],
        '>' => [0x30, 0x18, 0x0C, 0x06, 0x0C, 0x18, 0x30, 0x00],
        '|' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        _ => [0x00; 8],
    }
}
