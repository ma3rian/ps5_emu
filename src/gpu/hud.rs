use crate::hle::nid_stats;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

static HUD_VISIBLE: AtomicBool = AtomicBool::new(true);
static VSYNC_ENABLED: AtomicBool = AtomicBool::new(true);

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

    if !is_hud_visible() {
        return Vec::new();
    }

    let (resolved, stubbed, db_total) = nid_stats();
    let sync_label = if is_vsync_enabled() { "ON (FIFO)" } else { "OFF (UNCAP)" };

    let lines = [
        "PS5_EMU  VULKAN 1.4  RTX 4080 SUPER".to_string(),
        format!("FPS: {:5.1} ({:4.1} MS)  VSYNC: {}", metrics.fps_smooth, metrics.frame_ms, sync_label),
        format!("PM4 DRAWS: {}   PIPELINES: {}", metrics.total_draws, cached_pipelines),
        format!("NIDS: {} HLE / {} STUB ({} DB)", resolved, stubbed, db_total),
        "KEYS: F1 HUD  F2 VSYNC  F11 FULLSCREEN".to_string(),
    ];

    let mut verts: Vec<f32> = Vec::with_capacity(6144 * 8);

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
    let z = 0.001f32;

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
        '/' => [0x06, 0x0C, 0x18, 0x30, 0x60, 0x40, 0x00, 0x00],
        '(' => [0x0C, 0x18, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00],
        ')' => [0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        _ => [0x00; 8],
    }
}
