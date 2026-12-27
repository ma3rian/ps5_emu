#[cfg(target_os = "windows")]
pub mod win32_shim;
mod dynlib;
mod gpu;
mod hle;
mod loader;
mod syscall;

use goblin::elf::{program_header::*, Elf};
use sdl3::event::{Event, WindowEvent};
use sdl3::gamepad::Button;
use sdl3::keyboard::{Keycode, Mod};
use sdl3::mouse::MouseButton;
use std::arch::asm;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;
use std::thread;
use std::time::Duration;

const PAGE_SIZE: usize = 0x1000;
const GUEST_BASE: usize = 0x0000_0008_0000_0000;
const GUEST_STACK_ADDR: usize = 0x0000_0009_0000_0000;
const GUEST_STACK_SIZE: usize = 0x20_0000;
const GUEST_TLS_ADDR: usize = 0x0000_0009_1000_0000;
const GUEST_TLS_SIZE: usize = 0x1_0000;
const GUEST_DEMO_FB_ADDR: usize = 0x0000_0010_0000_0000;
#[allow(dead_code)]
const RECENT_LIST_PATH: &str = "./save_data/recent_titles.txt";

#[allow(dead_code)]
fn load_recent_titles() -> Vec<String> {
    fs::read_to_string(RECENT_LIST_PATH)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

fn canonical_key(p: &str) -> String {
    std::fs::canonicalize(p)
        .unwrap_or_else(|_| PathBuf::from(p))
        .to_string_lossy()
        .into_owned()
}

fn record_recent_title(path: &str) {
    if path.starts_with("--") {
        return;
    }
    let key = canonical_key(path);
    let _ = fs::create_dir_all("./save_data");
    let _ = fs::write("./save_data/recent_titles.txt", format!("{}
", key));
}

fn build_launcher_entries(search_dir: Option<&Path>) -> (Vec<(String, String)>, Vec<String>) {
    let _ = fs::create_dir_all("./games");
    let mut items: Vec<(String, String)> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut recent_key: Option<String> = None;

    if let Ok(text) = fs::read_to_string("./save_data/recent_titles.txt") {
        if let Some(first_line) = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("--")) {
            let p = Path::new(first_line);
            if p.exists() {
                let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("RECENT GAME").to_ascii_uppercase();
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("ELF").to_ascii_uppercase();
                let kb = fs::metadata(p).map(|m| m.len() / 1024).unwrap_or(0);
                items.push((name, format!("[RECENT] [{}] {} KB", ext, kb)));
                paths.push(first_line.to_string());
                recent_key = Some(canonical_key(first_line));
            }
        }
    }

    if recent_key.is_none() {
        items.push(("RECENT".to_string(), "[RECENT] EMPTY SLOT".to_string()));
        paths.push("--empty-recent".to_string());
    }

    let candidates = if let Some(dir) = search_dir {
        loader::scan_ps5_binaries(&[dir])
    } else {
        loader::scan_ps5_binaries(&[Path::new("./games")])
    };

    let mut seen_keys: Vec<String> = Vec::new();
    for path in &candidates {
        let path_str = path.to_string_lossy().into_owned();
        let key = canonical_key(&path_str);
        if seen_keys.contains(&key) {
            continue;
        }
        seen_keys.push(key);
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("PS5 TITLE").to_ascii_uppercase();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("BIN").to_ascii_uppercase();
        let kb = fs::metadata(path).map(|m| m.len() / 1024).unwrap_or(0);
        items.push((name, format!("[{}] {} KB", ext, kb)));
        paths.push(path_str);
    }

    let mut save_count = 0usize;
    let mut save_bytes = 0u64;
    if let Ok(entries) = fs::read_dir("./save_data") {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.file_name().and_then(|n| n.to_str()) != Some("recent_titles.txt")
                && p.file_name().and_then(|n| n.to_str()) != Some("profiles.txt")
            {
                save_count += 1;
                save_bytes += fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            }
        }
    }

    items.push((
        format!("LOCAL PROFILE: {}", hle::net::current_profile_label()),
        "[ENTER] SWITCH  [E] RENAME".to_string(),
    ));
    paths.push("--profile".to_string());

    items.push((
        format!("SAVEDATA ({} FILES, {} KB)", save_count, save_bytes.div_ceil(1024)),
        "[ENTER / DEL] CLEAR".to_string(),
    ));
    paths.push("--clear-saves".to_string());

    (items, paths)
}

fn clear_savedata_files() {
    if let Ok(entries) = fs::read_dir("./save_data") {
        for entry in entries.flatten() {
            if entry.file_name() != "recent_titles.txt" {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn align_down(addr: usize, align: usize) -> usize {
    addr & !(align - 1)
}

fn align_up(addr: usize, align: usize) -> usize {
    (addr + align - 1) & !(align - 1)
}

#[cfg(target_os = "windows")]
fn elf_flags_to_prot(_p_flags: u32) -> i32 { 0 }
#[cfg(unix)]
fn elf_flags_to_prot(p_flags: u32) -> i32 {
    let mut prot = 0;
    if p_flags & PF_R != 0 {
        prot |= libc::PROT_READ;
    }
    if p_flags & PF_W != 0 {
        prot |= libc::PROT_WRITE;
    }
    if p_flags & PF_X != 0 {
        prot |= libc::PROT_EXEC;
    }
    prot
}

#[cfg(target_os = "windows")]
fn run_guest_video_demo() {}
#[cfg(unix)]
fn run_guest_video_demo() {
    let width: u32 = 1280;
    let height: u32 = 720;
    let fb_bytes = (width * height * 4) as usize;

    unsafe {
        let fb_ptr = libc::mmap(
            GUEST_DEMO_FB_ADDR as *mut libc::c_void,
            fb_bytes,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
            -1,
            0,
        );
        if fb_ptr == libc::MAP_FAILED {
            panic!("Failed to map guest demo framebuffer at {:#x}", GUEST_DEMO_FB_ADDR);
        }

        println!(
            "[Guest Demo] Mapped 1280x720 RGBA framebuffer in guest RAM at {:#x}",
            GUEST_DEMO_FB_ADDR
        );

        let pixels = std::slice::from_raw_parts_mut(fb_ptr as *mut u32, (width * height) as usize);
        let mut frame: u32 = 0;

        loop {
            for y in 0..height {
                let row_offset = (y * width) as usize;
                let g = ((y * 255) / height) as u8;
                for x in 0..width {
                    let r = (((x + frame * 4) * 255) / width) as u8;
                    let b = (((x ^ y).wrapping_add(frame * 2)) & 0xff) as u8;
                    pixels[row_offset + x as usize] =
                        0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
                }
            }

            hle::video_out::present_frame(fb_ptr as *const u8, width, height);
            frame = frame.wrapping_add(1);
        }
    }
}
fn run_graphical_title_picker(
    event_pump: &mut sdl3::EventPump,
    window: &mut sdl3::video::Window,
    gp_subsys: Option<&sdl3::GamepadSubsystem>,
    search_dir: Option<&Path>,
) -> Option<String> {
    let (mut items, mut paths) = build_launcher_entries(search_dir);
    let mut selected: usize = 0;
    let mut is_fullscreen = false;
    let mut frames_shown: u32 = 0;
    let mut editing_profile: Option<String> = None;
    let mut play_focused = false;
    let mut focus_dots = false;
    let mut scroll_pos: f32 = 0.0;
    let mut edge_vel: f32 = 0.0;
    let mut menu_open = false;
    let mut menu_focused = false;
    let mut gear_open = false;
    let mut gear_focused = false;
    let mut gear_idx: usize = 0;
    let mut fps_typing = false;
    let mut fps_buf = String::new();
    let mut menu_idx: usize = 0;
    let mut keymap_open = false;
    let mut keymap_idx: usize = 0;
    let mut keymap_waiting = false;
    let mut keymap_nordic = true;
    let mut keymap_binds: Vec<(String, String)> = vec![
        ("CROSS (X)".to_string(), "SPACE".to_string()),
        ("CIRCLE (O)".to_string(), "C".to_string()),
        ("SQUARE".to_string(), "X".to_string()),
        ("TRIANGLE".to_string(), "Z".to_string()),
        ("D-PAD UP".to_string(), "UP".to_string()),
        ("D-PAD DOWN".to_string(), "DOWN".to_string()),
        ("D-PAD LEFT".to_string(), "LEFT".to_string()),
        ("D-PAD RIGHT".to_string(), "RIGHT".to_string()),
    ];
    if let Ok(saved_km) = fs::read_to_string("./save_data/keymap.txt") {
        for line in saved_km.lines() {
            if let Some(val) = line.strip_prefix("NORDIC=") {
                keymap_nordic = val.trim() == "1";
            } else if let Some((k, v)) = line.split_once('=') {
                if let Some(entry) = keymap_binds.iter_mut().find(|(lbl, _)| lbl == k.trim()) {
                    entry.1 = v.trim().to_string();
                }
            }
        }
    }
    let mut audio_enabled = true;
    let mut calibrated = false;
    let mut calib_open = false;
    let mut calib_idx: usize = 0;
    let mut active_gp: Option<sdl3::gamepad::Gamepad> = gp_subsys.as_ref().and_then(|s| s.gamepads().ok().and_then(|ids| ids.into_iter().next().and_then(|id| s.open(id).ok())));

    loop {
        for event in event_pump.poll_iter() {
                if keymap_open {
                let total_rows = keymap_binds.len() + 3;
                let mut act_km = false;
                if keymap_waiting {
                    if let Event::KeyDown { keycode: Some(kc), repeat: false, .. } = event {
                        if kc == Keycode::Escape {
                            keymap_waiting = false;
                        } else if keymap_idx >= 1 && keymap_idx <= keymap_binds.len() {
                            let label = match kc {
                                Keycode::Space => "SPACE".to_string(),
                                Keycode::Return => "ENTER".to_string(),
                                Keycode::Up => "UP".to_string(),
                                Keycode::Down => "DOWN".to_string(),
                                Keycode::Left => "LEFT".to_string(),
                                Keycode::Right => "RIGHT".to_string(),
                                Keycode::LShift | Keycode::RShift => "SHIFT".to_string(),
                                Keycode::LCtrl | Keycode::RCtrl => "CTRL".to_string(),
                                Keycode::Tab => "TAB".to_string(),
                                Keycode::LeftBracket => if keymap_nordic { "AA".to_string() } else { "[".to_string() },
                                Keycode::Semicolon => if keymap_nordic { "OE".to_string() } else { ";".to_string() },
                                Keycode::Apostrophe => if keymap_nordic { "AE".to_string() } else { "'".to_string() },
                                _ => kc.name().to_ascii_uppercase(),
                            };
                            keymap_binds[keymap_idx - 1].1 = label;
                            keymap_waiting = false;
                            let _ = fs::create_dir_all("./save_data");
                            let mut dump = format!("NORDIC={}
", if keymap_nordic { 1 } else { 0 });
                            for (b, k) in &keymap_binds { dump.push_str(&format!("{}={}
", b, k)); }
                            let _ = fs::write("./save_data/keymap.txt", dump);
                            gpu::hud::notify_save_activity("KEY BINDING SAVED");
                        }
                    }
                    continue;
                }
                match event {
                    Event::Quit { .. } => std::process::exit(0),
                    Event::KeyDown { keycode: Some(Keycode::Escape), repeat: false, .. }

                    | Event::GamepadButtonDown { button: Button::East | Button::Guide, .. } => { keymap_open = false; }
                    Event::KeyDown { keycode: Some(Keycode::Up | Keycode::W), .. }
                    | Event::GamepadButtonDown { button: Button::DPadUp, .. } => {
                        keymap_idx = if keymap_idx == 0 { total_rows - 1 } else { keymap_idx - 1 };
                    }
                    Event::KeyDown { keycode: Some(Keycode::Down | Keycode::S), .. }
                    | Event::GamepadButtonDown { button: Button::DPadDown, .. } => {
                        keymap_idx = (keymap_idx + 1) % total_rows;
                    }
                    Event::KeyDown { keycode: Some(Keycode::Left | Keycode::Right), repeat: false, .. } if keymap_idx == 0 => {
                        keymap_nordic = !keymap_nordic;
                    }
                    Event::MouseMotion { x, y, .. } => {
                        let (win_w, win_h) = window.size();
                        let mx = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                        let my = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                        if mx >= 600.0 && mx <= 1190.0 && my >= 142.0 && my <= 142.0 + (total_rows as f32) * 44.0 {
                            let r = ((my - 142.0) / 44.0).floor() as usize;
                            if r < total_rows { keymap_idx = r; }
                        }
                    }
                    Event::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => {
                        let (win_w, win_h) = window.size();
                        let mx = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                        let my = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                        if mx >= 600.0 && mx <= 1190.0 && my >= 142.0 && my <= 142.0 + (total_rows as f32) * 44.0 {
                            let r = ((my - 142.0) / 44.0).floor() as usize;
                            if r < total_rows { keymap_idx = r; act_km = true; }
                        }
                    }
                    Event::KeyDown { keycode: Some(Keycode::Return | Keycode::Space), repeat: false, .. }
                    | Event::GamepadButtonDown { button: Button::South, .. } => { act_km = true; }
                    _ => {}
                }
                if act_km {
                    if keymap_idx == 0 {
                        keymap_nordic = !keymap_nordic;
                        let _ = fs::create_dir_all("./save_data");
                        let mut dump = format!("NORDIC={}
", if keymap_nordic { 1 } else { 0 });
                        for (b, k) in &keymap_binds { dump.push_str(&format!("{}={}
", b, k)); }
                        let _ = fs::write("./save_data/keymap.txt", dump);
                        gpu::hud::notify_save_activity(if keymap_nordic { "LAYOUT: NORDIC QWERTY" } else { "LAYOUT: US ANSI QWERTY" });
                    } else if keymap_idx >= 1 && keymap_idx <= keymap_binds.len() {
                        keymap_waiting = true;
                    } else if keymap_idx == keymap_binds.len() + 1 {
                        keymap_binds = vec![
                            ("CROSS (X)".to_string(), "SPACE".to_string()),
                            ("CIRCLE (O)".to_string(), "C".to_string()),
                            ("SQUARE".to_string(), "X".to_string()),
                            ("TRIANGLE".to_string(), "Z".to_string()),
                            ("D-PAD UP".to_string(), "UP".to_string()),
                            ("D-PAD DOWN".to_string(), "DOWN".to_string()),
                            ("D-PAD LEFT".to_string(), "LEFT".to_string()),
                            ("D-PAD RIGHT".to_string(), "RIGHT".to_string()),
                        ];
                        let _ = fs::remove_file("./save_data/keymap.txt");
                        gpu::hud::notify_save_activity("KEYMAP RESET TO DEFAULTS");
                    } else {
                        keymap_open = false;
                    }
                }
                continue;
            }
            if calib_open {
                let mut act_cal = false;
                match event {
                    Event::Quit { .. } => std::process::exit(0),
                    Event::GamepadAdded { which, .. } => {
                        if let Some(ref sub) = gp_subsys {
                            if let Ok(gp) = sub.open(which) {
                                active_gp = Some(gp);
                            }
                        }
                    }
                    Event::KeyDown { keycode: Some(Keycode::Escape), repeat: false, .. }

                    | Event::GamepadButtonDown { button: Button::East | Button::Guide, .. } => {
                        calib_open = false;
                    }
                    Event::KeyDown { keycode: Some(Keycode::Up | Keycode::W), .. }
                    | Event::GamepadButtonDown { button: Button::DPadUp, .. } => {
                        calib_idx = if calib_idx == 0 { 4 } else { calib_idx - 1 };
                    }
                    Event::KeyDown { keycode: Some(Keycode::Down | Keycode::S), .. }
                    | Event::GamepadButtonDown { button: Button::DPadDown, .. } => {
                        calib_idx = (calib_idx + 1) % 5;
                    }
                    Event::KeyDown { keycode: Some(Keycode::Left | Keycode::A), .. }
                    | Event::GamepadButtonDown { button: Button::DPadLeft, .. } if calib_idx == 2 => {
                        hle::pad::step_lightbar_palette(-1);
                    }
                    Event::KeyDown { keycode: Some(Keycode::Right | Keycode::D), .. }
                    | Event::GamepadButtonDown { button: Button::DPadRight, .. } if calib_idx == 2 => {
                        hle::pad::step_lightbar_palette(1);
                    }
                    Event::MouseMotion { x, y, mousestate, .. } => {
                        let (win_w, win_h) = window.size();
                        let mx = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                        let my = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                        if mousestate.left() && mx >= 590.0 && mx <= 1190.0 && my >= 514.0 && my <= 564.0 {
                            calib_idx = 2;
                            hle::pad::pick_spectrum_uv((mx - 590.0) / 600.0, (my - 516.0) / 46.0);
                        } else if mx >= 590.0 && mx <= 1190.0 && my >= 162.0 && my <= 482.0 {
                            let r = ((my - 162.0) / 64.0).floor() as usize;
                            if r < 5 { calib_idx = r; }
                        }
                    }
                    Event::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => {
                        let (win_w, win_h) = window.size();
                        let mx = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                        let my = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                        if mx >= 590.0 && mx <= 1190.0 && my >= 162.0 && my <= 482.0 {
                            let r = ((my - 162.0) / 64.0).floor() as usize;
                            if r < 5 { calib_idx = r; act_cal = true; }
                        } else if mx >= 590.0 && mx <= 1190.0 && my >= 514.0 && my <= 564.0 {
                            calib_idx = 2;
                            hle::pad::pick_spectrum_uv((mx - 590.0) / 600.0, (my - 516.0) / 46.0);
                        }
                    }
                    Event::KeyDown { keycode: Some(Keycode::Return | Keycode::Space), repeat: false, .. }
                    | Event::GamepadButtonDown { button: Button::South, .. } => {
                        act_cal = true;
                    }
                    _ => {}
                }
                if act_cal {
                    match calib_idx {
                        0 => {
                            hle::pad::calibrate_center_now();
                            calibrated = true;
                            gpu::hud::notify_save_activity("STICKS ZEROED & SAVED");
                        }
                        1 => {
                            hle::pad::cycle_deadzone();
                        }
                        2 => {
                            hle::pad::step_lightbar_palette(1);
                            hle::pad::cycle_controller_special_mode();
                        }
                        3 => {
                            hle::pad::trigger_test_rumble();
                            if let Some(ref mut gp) = active_gp {
                                let _ = gp.set_rumble(45000, 45000, 350);
                            }
                            gpu::hud::notify_save_activity("RUMBLE & LED TEST");
                        }
                        4 => {
                            calib_open = false;
                        }
                        _ => {}
                    }
                }
                continue;
            }
            if gear_open {
                let vsync_on = gpu::hud::is_vsync_enabled();
                let max_row = if vsync_on { 3 } else { 4 };
                if fps_typing {
                    if let Event::KeyDown { keycode: Some(kc), repeat: false, .. } = event {
                        match kc {
                            Keycode::Escape => { fps_typing = false; fps_buf.clear(); }
                            Keycode::Backspace => { fps_buf.pop(); }
                            Keycode::Return => {
                                let val: u32 = fps_buf.parse().unwrap_or(0);
                                gpu::hud::set_fps_cap(val);
                                fps_typing = false;
                                fps_buf.clear();
                                let cap = gpu::hud::get_fps_cap();
                                gpu::hud::notify_save_activity(if cap == 0 { "FPS LIMIT: UNCAPPED" } else { "FPS LIMIT UPDATED" });
                            }
                            _ => {
                                let d = match kc {
                                    Keycode::_0 => Some('0'), Keycode::_1 => Some('1'), Keycode::_2 => Some('2'),
                                    Keycode::_3 => Some('3'), Keycode::_4 => Some('4'), Keycode::_5 => Some('5'),
                                    Keycode::_6 => Some('6'), Keycode::_7 => Some('7'), Keycode::_8 => Some('8'),
                                    Keycode::_9 => Some('9'), _ => None,
                                };
                                if let Some(ch) = d {
                                    if fps_buf.len() < 3 { fps_buf.push(ch); }
                                }
                            }
                        }
                    }
                    continue;
                }
                let mut act_g = false;
                match event {
                    Event::Quit { .. } => std::process::exit(0),
                    Event::KeyDown { keycode: Some(Keycode::Escape), repeat: false, .. }

                    | Event::GamepadButtonDown { button: Button::East | Button::Guide | Button::Start, .. } => { gear_open = false; }
                    Event::KeyDown { keycode: Some(Keycode::Up | Keycode::W), .. }
                    | Event::GamepadButtonDown { button: Button::DPadUp, .. } => {
                        gear_idx = if gear_idx == 0 { max_row } else { gear_idx - 1 };
                    }
                    Event::KeyDown { keycode: Some(Keycode::Down | Keycode::S), .. }
                    | Event::GamepadButtonDown { button: Button::DPadDown, .. } => {
                        gear_idx = if gear_idx >= max_row { 0 } else { gear_idx + 1 };
                    }
                    Event::KeyDown { keycode: Some(Keycode::Left | Keycode::Right), .. } if !vsync_on && gear_idx == 4 => {
                        let cur = gpu::hud::get_fps_cap();
                        let is_right = matches!(event, Event::KeyDown { keycode: Some(Keycode::Right), .. });
                        let next = if is_right {
                            if cur == 0 || cur >= 999 { 0 } else { (cur + 15).min(999) }
                        } else if cur == 0 { 990 } else { cur.saturating_sub(15).max(60) };
                        gpu::hud::set_fps_cap(next);
                    }
                    Event::MouseMotion { x, y, mousestate, .. } => {
                        let (win_w, win_h) = window.size();
                        let mx = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                        let my = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                        if !vsync_on && mousestate.left() && mx >= 732.0 && mx <= 1186.0 && my >= 192.0 && my <= 276.0 {
                            gear_idx = 4;
                            let ratio = ((mx - 732.0) / 454.0).clamp(0.0, 1.0);
                            if ratio >= 0.98 { gpu::hud::set_fps_cap(0); } else { gpu::hud::set_fps_cap(60 + (ratio * 939.0).round() as u32); }
                        } else if mx >= 708.0 && mx <= 1222.0 && my >= 138.0 {
                            let off = if !vsync_on && my >= 288.0 { 96.0 } else { 0.0 };
                            if !vsync_on && my >= 192.0 && my <= 276.0 {
                                gear_idx = 4;
                            } else if my >= 138.0 + off {
                                let r = ((my - 138.0 - off) / 58.0).floor() as usize;
                                if r < 4 { gear_idx = r; }
                            }
                        }
                    }
                    Event::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => {
                        let (win_w, win_h) = window.size();
                        let mx = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                        let my = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                        let dh = if vsync_on { 324.0 } else { 422.0 };
                        if mx < 690.0 || mx > 1240.0 || my < 72.0 || my > 72.0 + dh {
                            gear_open = false;
                        } else if !vsync_on && mx >= 718.0 && mx <= 1212.0 && my >= 192.0 && my <= 276.0 {
                            gear_idx = 4;
                            if my <= 228.0 {
                                fps_typing = true;
                                fps_buf.clear();
                            } else {
                                let ratio = ((mx - 732.0) / 454.0).clamp(0.0, 1.0);
                                if ratio >= 0.98 { gpu::hud::set_fps_cap(0); } else { gpu::hud::set_fps_cap(60 + (ratio * 939.0).round() as u32); }
                            }
                        } else if mx >= 708.0 && mx <= 1222.0 && my >= 138.0 {
                            let off = if !vsync_on && my >= 288.0 { 96.0 } else { 0.0 };
                            let r = ((my - 138.0 - off) / 58.0).floor() as usize;
                            if r < 4 { gear_idx = r; act_g = true; }
                        }
                    }
                    Event::KeyDown { keycode: Some(Keycode::Return | Keycode::Space), repeat: false, .. }
                    | Event::GamepadButtonDown { button: Button::South, .. } => { act_g = true; }
                    _ => {}
                }
                if act_g {
                    match gear_idx {
                        0 => {
                            let next = !gpu::hud::is_vsync_enabled();
                            gpu::hud::set_vsync_flag(next);
                            gpu::hud::notify_save_activity(if next { "V-SYNC: ON" } else { "V-SYNC: OFF" });
                        }
                        1 => { gpu::hud::toggle_hud(); }
                        2 => { is_fullscreen = !is_fullscreen; let _ = window.set_fullscreen(is_fullscreen); }
                        3 => { audio_enabled = !audio_enabled; gpu::hud::notify_save_activity(if audio_enabled { "AUDIO: ON" } else { "AUDIO: OFF (MUTED)" }); }
                        4 if !vsync_on => { fps_typing = true; fps_buf.clear(); }
                        _ => {}
                    }
                }
                continue;
            }
            if menu_open {
                let mut activate_menu = false;
                match event {
                    Event::Quit { .. } => std::process::exit(0),
                    Event::KeyDown { keycode: Some(Keycode::Escape), repeat: false, .. }

                    | Event::GamepadButtonDown { button: Button::East | Button::Guide | Button::Start, .. } => {
                        menu_open = false;
                    }
                    Event::KeyDown { keycode: Some(Keycode::Up | Keycode::W), .. }
                    | Event::GamepadButtonDown { button: Button::DPadUp, .. } => {
                        menu_idx = if menu_idx == 0 { 2 } else { menu_idx - 1 };
                    }
                    Event::KeyDown { keycode: Some(Keycode::Down | Keycode::S), .. }
                    | Event::GamepadButtonDown { button: Button::DPadDown, .. } => {
                        menu_idx = (menu_idx + 1) % 3;
                    }
                    Event::MouseMotion { x, y, .. } => {
                        let (win_w, win_h) = window.size();
                        let mx = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                        let my = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                        if mx >= 738.0 && mx <= 1222.0 && my >= 138.0 && my <= 306.0 {
                            let row = ((my - 138.0) / 56.0).floor() as usize;
                            if row < 3 { menu_idx = row; }
                        }
                    }
                    Event::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => {
                        let (win_w, win_h) = window.size();
                        let mx = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                        let my = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                        if mx < 720.0 || mx > 1240.0 || my < 72.0 || my > 336.0 {
                            menu_open = false;
                        } else if mx >= 738.0 && mx <= 1222.0 && my >= 138.0 && my <= 306.0 {
                            let row = ((my - 138.0) / 56.0).floor() as usize;
                            if row < 3 { menu_idx = row; activate_menu = true; }
                        }
                    }
                    Event::KeyDown { keycode: Some(Keycode::Return | Keycode::Space), repeat: false, .. }
                    | Event::GamepadButtonDown { button: Button::South, .. } => { activate_menu = true; }
                    _ => {}
                }
                if activate_menu {
                    match menu_idx {
                        0 => { menu_open = false; calib_open = true; calib_idx = 0; }
                        1 => {
                            menu_open = false;
                            keymap_open = true;
                            keymap_idx = 0;
                            keymap_waiting = false;
                        }
                        2 => std::process::exit(0),
                        _ => {}
                    }
                }
                continue;
            }
            if let Some(ref mut buf) = editing_profile {
            match event {
                    Event::Quit { .. } => std::process::exit(0),
                    Event::KeyDown { keycode: Some(Keycode::Escape), .. } => {
                        editing_profile = None;
                        for i in 0..paths.len() {
                            if paths[i] == "--profile" {
                                items[i].0 = format!("LOCAL PROFILE: {}", hle::net::current_profile_label());
                            } else if paths[i] == "--rename-profile" {
                                items[i].0 = format!("RENAME PROFILE ({})", hle::net::current_profile_name());
                                items[i].1 = "[ENTER / E] TYPE NEW NAME".to_string();
                            }
                        }
                    }
                    Event::KeyDown { keycode: Some(Keycode::Return), repeat: false, .. } => {
                        let final_name = buf.clone();
                        editing_profile = None;
                        hle::net::set_current_profile_name(&final_name);
                        for i in 0..paths.len() {
                            if paths[i] == "--profile" {
                                items[i].0 = format!("LOCAL PROFILE: {}", hle::net::current_profile_label());
                            } else if paths[i] == "--rename-profile" {
                                items[i].0 = format!("RENAME PROFILE ({})", hle::net::current_profile_name());
                                items[i].1 = "[ENTER / E] TYPE NEW NAME".to_string();
                            }
                        }
                        gpu::hud::notify_save_activity(&format!("SAVED: {}", hle::net::current_profile_name()));
                    }
                    Event::KeyDown { keycode: Some(Keycode::Backspace), .. } => {
                        buf.pop();
                        items[selected].0 = format!("TYPE NAME: {}_", buf);
                    }
                    Event::KeyDown { keycode: Some(kc), .. } => {
                        let ch = match kc {
                            Keycode::Space => Some(' '),
                            Keycode::Minus => Some('-'),
                            Keycode::A => Some('A'), Keycode::B => Some('B'), Keycode::C => Some('C'),
                            Keycode::D => Some('D'), Keycode::E => Some('E'), Keycode::F => Some('F'),
                            Keycode::G => Some('G'), Keycode::H => Some('H'), Keycode::I => Some('I'),
                            Keycode::J => Some('J'), Keycode::K => Some('K'), Keycode::L => Some('L'),
                            Keycode::M => Some('M'), Keycode::N => Some('N'), Keycode::O => Some('O'),
                            Keycode::P => Some('P'), Keycode::Q => Some('Q'), Keycode::R => Some('R'),
                            Keycode::S => Some('S'), Keycode::T => Some('T'), Keycode::U => Some('U'),
                            Keycode::V => Some('V'), Keycode::W => Some('W'), Keycode::X => Some('X'),
                            Keycode::Y => Some('Y'), Keycode::Z => Some('Z'),
                            Keycode::_0 => Some('0'), Keycode::_1 => Some('1'), Keycode::_2 => Some('2'),
                            Keycode::_3 => Some('3'), Keycode::_4 => Some('4'), Keycode::_5 => Some('5'),
                            Keycode::_6 => Some('6'), Keycode::_7 => Some('7'), Keycode::_8 => Some('8'),
                            Keycode::_9 => Some('9'),
                            _ => None,
                        };
                        if let Some(c) = ch {
                            if buf.len() < 16 {
                                buf.push(c);
                                items[selected].0 = format!("TYPE NAME: {}_", buf);
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match event {
                Event::Quit { .. } => std::process::exit(0),
                Event::KeyDown {
                    keycode: Some(Keycode::Escape),
                    repeat: false,
                    ..
                }
                | Event::GamepadButtonDown {
                    button: Button::Guide | Button::Start,
                    ..
                } => {
                    menu_open = !menu_open;
                    continue;
                }
                Event::GamepadButtonDown {
                    button: Button::East,
                    ..
                } => return None,
                Event::KeyDown {
                    keycode: Some(Keycode::E),
                    repeat: false,
                    ..
                } if paths.get(selected).map(|s| s == "--profile").unwrap_or(false) => {
                    items[selected].0 = "TYPE NAME: _".to_string();
                    items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                    editing_profile = Some(String::new());
                }
                Event::KeyDown {
                    keycode: Some(Keycode::Down | Keycode::S),
                    ..
                }
                | Event::GamepadButtonDown {
                    button: Button::DPadDown,
                    ..
                } => {
                    if menu_focused { menu_focused = false; } else { menu_focused = false;
                        focus_dots = true; }
                }
                Event::KeyDown {
                    keycode: Some(Keycode::Up | Keycode::W),
                    ..
                }
                | Event::GamepadButtonDown {
                    button: Button::DPadUp,
                    ..
                } => {
                    if gear_focused { gear_open = true; menu_open = false; continue; }
                    if menu_focused { menu_open = true; gear_open = false; continue; }
                    if focus_dots { focus_dots = false; play_focused = true; } else if play_focused { play_focused = false; } else { menu_focused = true; }
                }
                Event::KeyDown {
                    keycode: Some(Keycode::Left | Keycode::A),
                    ..
                }
                | Event::GamepadButtonDown {
                    button: Button::DPadLeft,
                    ..
                } => {
                    if menu_focused { menu_focused = false; gear_focused = true; continue; }
                    gear_focused = false;
                    selected = if selected == 0 { paths.len() - 1 } else { selected - 1 };
                    let max_s = ((paths.len().saturating_sub(5)) as f32 * 184.0).max(0.0); scroll_pos = ((selected.saturating_sub(1)) as f32 * 184.0).clamp(0.0, max_s);
                }
                Event::KeyDown {
                    keycode: Some(Keycode::Right | Keycode::D),
                    ..
                }
                | Event::GamepadButtonDown {
                    button: Button::DPadRight,
                    ..
                } => {
                    if gear_focused { gear_focused = false; menu_focused = true; continue; }
                    menu_focused = false;
                    selected = (selected + 1) % paths.len();
                    let max_s = ((paths.len().saturating_sub(5)) as f32 * 184.0).max(0.0); scroll_pos = ((selected.saturating_sub(1)) as f32 * 184.0).clamp(0.0, max_s);
                }
                Event::KeyDown {
                    keycode: Some(Keycode::Delete | Keycode::Backspace),
                    repeat: false,
                    ..
                }
                | Event::GamepadButtonDown {
                    button: Button::West,
                    ..
                } => {
                    clear_savedata_files();
                    println!("[SaveData] Cleared all savedata files in ./save_data");
                    let rebuilt = build_launcher_entries(search_dir);
                    items = rebuilt.0;
                    paths = rebuilt.1;
                    selected = selected.min(paths.len().saturating_sub(1));
                }
                Event::GamepadButtonDown {
                    button: Button::South,
                    ..
                } => {
                    if paths[selected] == "--rename-profile" {
                        let cur = hle::net::current_profile_name();
                        items[selected].0 = format!("TYPE NAME: {}_", cur);
                        items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                        editing_profile = Some(cur);
                        continue;
                    }
                    if gear_focused { gear_open = true; menu_open = false; continue; }
                    if menu_focused { menu_open = true; gear_open = false; continue; }
                    if focus_dots {
                        focus_dots = false;
                        if paths.get(selected).map(|s| s == "--profile").unwrap_or(false) {
                            items[selected].0 = "TYPE NAME: _".to_string();
                            items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                            editing_profile = Some(String::new());
                        } else if let Some(chosen) = browse_for_ps5_binary() {
                            record_recent_title(&chosen);
                            return Some(chosen);
                        }
                        continue;
                    }
                    if gear_focused { gear_open = true; menu_open = false; continue; }
                    if menu_focused { menu_open = true; gear_open = false; continue; }
                    if focus_dots {
                        focus_dots = false;
                        if paths.get(selected).map(|s| s == "--profile").unwrap_or(false) {
                            items[selected].0 = "TYPE NAME: _".to_string();
                            items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                            editing_profile = Some(String::new());
                        } else if let Some(chosen) = browse_for_ps5_binary() {
                            record_recent_title(&chosen);
                            return Some(chosen);
                        }
                        continue;
                    }
                    if paths[selected] == "--empty-recent" {
                        gpu::hud::notify_save_activity("RECENT SLOT IS EMPTY");
                        continue;
                    }
                    if paths[selected] == "--profile" {
                        hle::net::cycle_local_profile();
                        items[selected].0 = format!("LOCAL PROFILE: {}", hle::net::current_profile_label());
                        gpu::hud::notify_save_activity(&hle::net::current_profile_label());
                        continue;
                    }
                    if paths[selected] == "--rename-profile" {
                        let cur = hle::net::current_profile_name();
                        items[selected].0 = format!("TYPE NAME: {}_", cur);
                        items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                        editing_profile = Some(cur);
                        continue;
                    }
                    if gear_focused { gear_open = true; menu_open = false; continue; }
                    if menu_focused { menu_open = true; gear_open = false; continue; }
                    if focus_dots {
                        focus_dots = false;
                        if paths.get(selected).map(|s| s == "--profile").unwrap_or(false) {
                            items[selected].0 = "TYPE NAME: _".to_string();
                            items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                            editing_profile = Some(String::new());
                        } else if let Some(chosen) = browse_for_ps5_binary() {
                            record_recent_title(&chosen);
                            return Some(chosen);
                        }
                        continue;
                    }
                    if paths[selected] == "--empty-recent" {
                        gpu::hud::notify_save_activity("RECENT SLOT IS EMPTY");
                        continue;
                    }
                    if paths[selected] == "--profile" {
                        hle::net::cycle_local_profile();
                        items[selected].0 = format!("LOCAL PROFILE: {}", hle::net::current_profile_label());
                        gpu::hud::notify_save_activity(&hle::net::current_profile_label());
                        continue;
                    }
                    if paths[selected] == "--clear-saves" {
                        clear_savedata_files();
                        let rebuilt = build_launcher_entries(search_dir);
                        items = rebuilt.0;
                        paths = rebuilt.1;
                        selected = selected.min(paths.len().saturating_sub(1));
                    } else {
                        record_recent_title(&paths[selected]);
                        return Some(paths[selected].clone());
                    }
                }
                Event::KeyDown {
                    keycode: Some(Keycode::Return | Keycode::Space),
                    keymod,
                    repeat: false,
                    ..
                } if !keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) && frames_shown > 10 => {
                    if paths[selected] == "--rename-profile" {
                        let cur = hle::net::current_profile_name();
                        items[selected].0 = format!("TYPE NAME: {}_", cur);
                        items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                        editing_profile = Some(cur);
                        continue;
                    }
                    if gear_focused { gear_open = true; menu_open = false; continue; }
                    if menu_focused { menu_open = true; gear_open = false; continue; }
                    if focus_dots {
                        focus_dots = false;
                        if paths.get(selected).map(|s| s == "--profile").unwrap_or(false) {
                            items[selected].0 = "TYPE NAME: _".to_string();
                            items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                            editing_profile = Some(String::new());
                        } else if let Some(chosen) = browse_for_ps5_binary() {
                            record_recent_title(&chosen);
                            return Some(chosen);
                        }
                        continue;
                    }
                    if paths[selected] == "--empty-recent" {
                        gpu::hud::notify_save_activity("RECENT SLOT IS EMPTY");
                        continue;
                    }
                    if paths[selected] == "--profile" {
                        hle::net::cycle_local_profile();
                        items[selected].0 = format!("LOCAL PROFILE: {}", hle::net::current_profile_label());
                        gpu::hud::notify_save_activity(&hle::net::current_profile_label());
                        continue;
                    }
                    if paths[selected] == "--clear-saves" {
                        clear_savedata_files();
                        let rebuilt = build_launcher_entries(search_dir);
                        items = rebuilt.0;
                        paths = rebuilt.1;
                        selected = selected.min(paths.len().saturating_sub(1));
                    } else {
                        record_recent_title(&paths[selected]);
                        return Some(paths[selected].clone());
                    }
                }
                Event::KeyDown {
                    keycode: Some(Keycode::F11),
                    repeat: false,
                    ..
                } => {
                    is_fullscreen = !is_fullscreen;
                    let _ = window.set_fullscreen(is_fullscreen);
                }
                Event::KeyDown {
                    keycode: Some(Keycode::Return),
                    keymod,
                    repeat: false,
                    ..
                } if keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) => {
                    is_fullscreen = !is_fullscreen;
                    let _ = window.set_fullscreen(is_fullscreen);
                }
                Event::MouseMotion { x, y, xrel, yrel, .. } => {
                    if xrel.abs() < 0.5 && yrel.abs() < 0.5 {
                        continue;
                    }
                    let (win_w, win_h) = window.size();
                    let sw = 1280.0f32;
                    let sh = 720.0f32;
                    let mx = if win_w > 0 { x * sw / (win_w as f32) } else { x };
                    let my = if win_h > 0 { y * sh / (win_h as f32) } else { y };

                    let btn_y = sh - 153.0;
                    let is_save_mgr = items.get(selected).map(|(t, _)| t.contains("SAVEDATA")).unwrap_or(false);
                    let btn_w = if is_save_mgr { 230.0 } else { 190.0 };

                    if mx >= 1094.0 && mx <= 1136.0 && my >= 26.0 && my <= 60.0 { gear_focused = true; menu_focused = false; edge_vel = 0.0; } else if mx >= 1148.0 && mx <= 1240.0 && my >= 26.0 && my <= 60.0 { menu_focused = true; gear_focused = false; edge_vel = 0.0; } else if my >= btn_y && my <= btn_y + 46.0 && mx >= 68.0 && mx <= 68.0 + btn_w {
                        focus_dots = false;
                    } else if my >= btn_y && my <= btn_y + 46.0 && mx >= 68.0 + btn_w + 18.0 && mx <= 68.0 + btn_w + 72.0 {
                        focus_dots = true;
                    } else if mx >= 960.0 && mx <= 1236.0 && my >= 104.0 && my <= 204.0 {
                        edge_vel = 0.0;
                        menu_focused = false;
                        if let Some(p_idx) = paths.iter().position(|p| p == "--profile") {
                            selected = p_idx;
                            focus_dots = false;
                        }
                    } else if mx >= 960.0 && mx <= 1236.0 && my >= 220.0 && my <= 320.0 {
                        edge_vel = 0.0;
                        menu_focused = false;
                        if let Some(s_idx) = paths.iter().position(|p| p == "--clear-saves") {
                            selected = s_idx;
                            focus_dots = false;
                        }
                    } else if my >= 104.0 && my <= 320.0 && mx < 64.0 {
                        edge_vel = -14.0 * ((64.0 - mx) / 64.0).clamp(0.25, 1.0);
                    } else if my >= 104.0 && my <= 320.0 && mx > 880.0 && mx < 945.0 {
                        edge_vel = 14.0 * ((mx - (sw - 64.0)) / 64.0).clamp(0.25, 1.0);
                    } else {
                        edge_vel = 0.0;
                        if my >= 104.0 && my <= 320.0 && mx >= 64.0 && mx <= 920.0 {
                            let mut cur_x = 64.0f32 - scroll_pos;
                            for idx in 0..paths.len() {
                                if paths[idx] == "--profile" || paths[idx] == "--clear-saves" {
                                    break;
                                }
                                let is_sel = idx == selected;
                                let size = if is_sel { 216.0 } else { 152.0 };
                                let ty = if is_sel { 104.0 } else { 122.0 };
                                if mx >= cur_x && mx <= cur_x + size && my >= ty && my <= ty + size {
                                    menu_focused = false;
                                    if idx != selected {
                                        selected = idx;
                                        focus_dots = false;
                                    }
                                    break;
                                }
                                cur_x += size + 22.0;
                            }
                        }
                    }
                }
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Right,
                    x,
                    y,
                    ..
                } => {
                    let (win_w, win_h) = window.size();
                    let x = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                    let y = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                    if y >= 100.0 && y <= 330.0 && x >= 64.0 && x <= 930.0 {
                        let mut cur_x = 64.0f32 - scroll_pos;
                        for idx in 0..paths.len() {
                            if paths[idx].starts_with("--") && paths[idx] != "--empty-recent" {
                                continue;
                            }
                            let size = if idx == selected { 216.0 } else { 152.0 };
                            if x >= cur_x && x <= cur_x + size {
                                if idx == 0 {
                                    let _ = fs::remove_file("./save_data/recent_titles.txt");
                                    items[0] = ("RECENT".to_string(), "[RECENT] EMPTY SLOT".to_string());
                                    paths[0] = "--empty-recent".to_string();
                                    gpu::hud::notify_save_activity("RECENT SLOT CLEARED");
                                }
                                break;
                            }
                            cur_x += size + 22.0;
                        }
                    }
                }
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Left,
                    x,
                    y,
                    ..
                } => {
                    let (win_w, win_h) = window.size();
                    let x = if win_w > 0 { x * 1280.0 / (win_w as f32) } else { x };
                    let y = if win_h > 0 { y * 720.0 / (win_h as f32) } else { y };
                    if x >= 1094.0 && x <= 1136.0 && y >= 26.0 && y <= 60.0 {
                        gear_open = !gear_open;
                        menu_open = false;
                        fps_typing = false;
                        continue;
                    }
                    if x >= 1148.0 && x <= 1240.0 && y >= 26.0 && y <= 60.0 {
                        menu_open = !menu_open;
                        gear_open = false;
                        continue;
                    }
                    let btn_y = 720.0 - 153.0;
                    let is_save_mgr = items.get(selected).map(|(t, _)| t.contains("SAVEDATA")).unwrap_or(false);
                    let btn_w = if is_save_mgr { 230.0 } else { 190.0 };

                    if y >= btn_y && y <= btn_y + 52.0 && x >= 68.0 + btn_w + 12.0 && x <= 68.0 + btn_w + 78.0 {
                        if paths.get(selected).map(|s| s == "--profile").unwrap_or(false) {
                            items[selected].0 = "TYPE NAME: _".to_string();
                            items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                            editing_profile = Some(String::new());
                        } else if let Some(chosen) = browse_for_ps5_binary() {
                            record_recent_title(&chosen);
                            return Some(chosen);
                        }
                    } else if y >= btn_y && y <= btn_y + 52.0 && x >= 65.0 && x <= 68.0 + btn_w {
                        if gear_focused { gear_open = true; menu_open = false; continue; }
                    if menu_focused { menu_open = true; gear_open = false; continue; }
                    if focus_dots {
                        focus_dots = false;
                        if paths.get(selected).map(|s| s == "--profile").unwrap_or(false) {
                            items[selected].0 = "TYPE NAME: _".to_string();
                            items[selected].1 = "[ENTER] SAVE   [ESC] CANCEL".to_string();
                            editing_profile = Some(String::new());
                        } else if let Some(chosen) = browse_for_ps5_binary() {
                            record_recent_title(&chosen);
                            return Some(chosen);
                        }
                        continue;
                    }
                    if paths[selected] == "--empty-recent" {
                        gpu::hud::notify_save_activity("RECENT SLOT IS EMPTY");
                        continue;
                    }
                    if paths[selected] == "--profile" {
                            hle::net::cycle_local_profile();
                            items[selected].0 = format!("LOCAL PROFILE: {}", hle::net::current_profile_label());
                            gpu::hud::notify_save_activity(&hle::net::current_profile_label());
                        } else if paths[selected] == "--clear-saves" {
                            clear_savedata_files();
                            let rebuilt = build_launcher_entries(search_dir);
                            items = rebuilt.0;
                            paths = rebuilt.1;
                            selected = selected.min(paths.len().saturating_sub(1));
                        } else {
                            record_recent_title(&paths[selected]);
                            return Some(paths[selected].clone());
                        }
                    } else if y >= 160.0 && y <= 245.0 && x <= 56.0 && scroll_pos > 1.0 {
                        scroll_pos = (scroll_pos - 184.0).max(0.0);
                    } else if y >= 160.0 && y <= 245.0 && x >= 1224.0 {
                        let max_s = ((paths.len().saturating_sub(5)) as f32 * 184.0).max(0.0);
                        scroll_pos = (scroll_pos + 184.0).min(max_s);
                    } else if x >= 960.0 && x <= 1236.0 && y >= 104.0 && y <= 204.0 {
                        if let Some(p_idx) = paths.iter().position(|p| p == "--profile") {
                            selected = p_idx;
                            hle::net::cycle_local_profile();
                            items[p_idx].0 = format!("LOCAL PROFILE: {}", hle::net::current_profile_label());
                            gpu::hud::notify_save_activity(&hle::net::current_profile_label());
                        }
                    } else if x >= 960.0 && x <= 1236.0 && y >= 220.0 && y <= 320.0 {
                        if let Some(s_idx) = paths.iter().position(|p| p == "--clear-saves") {
                            selected = s_idx;
                            clear_savedata_files();
                            let rebuilt = build_launcher_entries(search_dir);
                            items = rebuilt.0;
                            paths = rebuilt.1;
                            selected = selected.min(paths.len().saturating_sub(1));
                        }
                    } else if y >= 100.0 && y <= 330.0 && x >= 64.0 && x <= 930.0 {
                        let mut cur_x = 64.0f32 - scroll_pos;
                        for idx in 0..paths.len() {
                            let size = if idx == selected { 216.0 } else { 152.0 };
                            if x >= cur_x && x <= cur_x + size {
                                if idx == selected {
                                    if paths[idx] == "--empty-recent" {
                                        gpu::hud::notify_save_activity("RECENT SLOT IS EMPTY");
                                    } else if paths[idx] == "--profile" {
                                        hle::net::cycle_local_profile();
                                        items[idx].0 = format!("LOCAL PROFILE: {}", hle::net::current_profile_label());
                                        gpu::hud::notify_save_activity(&hle::net::current_profile_label());
                                    } else if paths[idx] == "--clear-saves" {
                                        clear_savedata_files();
                                        let rebuilt = build_launcher_entries(search_dir);
                                        items = rebuilt.0;
                                        paths = rebuilt.1;
                                        selected = selected.min(paths.len().saturating_sub(1));
                                    } else {
                                        record_recent_title(&paths[idx]);
                                        return Some(paths[idx].clone());
                                    }
                                } else {
                                    selected = idx;
                                }
                                break;
                            }
                            cur_x += size + 22.0;
                        }
                    }
                }
                Event::Window {
                    win_event: WindowEvent::Resized(w, h),
                    ..
                } => {
                    if w > 0 && h > 0 {
                        hle::video_out::on_window_resized(w as u32, h as u32);
                    }
                }
                _ => {}
            }
        }

        if edge_vel.abs() > 0.01 {
            let max_s = ((paths.len().saturating_sub(5)) as f32 * 184.0).max(0.0);
            scroll_pos = (scroll_pos + edge_vel).clamp(0.0, max_s);
        }
        let menu_items = vec![
            ("CALIBRATE CONTROLLER".to_string(), if calibrated { "CENTERED OK".to_string() } else { "OPEN HUB".to_string() }),
            ("KEYMAP".to_string(), if keymap_nordic { "NORDIC QWERTY".to_string() } else { "US ANSI QWERTY".to_string() }),
            ("QUIT EMULATOR".to_string(), "EXIT".to_string()),
        ];
        hle::pad::update_calibration_telemetry(active_gp.as_mut());
        if let Some((r, g, b)) = hle::pad::take_pending_led() {
            if let Some(ref mut gp) = active_gp {
                let _ = gp.set_led(r, g, b);
            }
        }
        hle::video_out::render_launcher_frame(&items, selected, scroll_pos, play_focused, focus_dots, menu_open, menu_focused, menu_idx, &menu_items, calib_open, calib_idx, keymap_open, keymap_idx, keymap_waiting, keymap_nordic, &keymap_binds, gear_open, gear_focused, gear_idx, fps_typing, &fps_buf, is_fullscreen, audio_enabled);
        frames_shown = frames_shown.saturating_add(1);
        if !gpu::hud::is_vsync_enabled() {
            thread::sleep(Duration::from_millis(2));
        }
    }
}
fn browse_for_ps5_binary() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let ps_script = "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.OpenFileDialog; $f.Filter = 'PS5 Binaries (*.elf;*.self;*.pkg)|*.elf;*.self;*.pkg|All Files (*.*)|*.*'; if ($f.ShowDialog() -eq 'OK') { Write-Output $f.FileName }";
        if let Ok(out) = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", ps_script])
            .output()
        {
            if out.status.success() {
                let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !p.is_empty() {
                    return Some(p);
                }
            }
        }
        return None;
    }
    #[cfg(not(target_os = "windows"))]
    {
    if let Ok(out) = std::process::Command::new("kdialog")
        .args(["--getopenfilename", ".", "*.elf *.self *.pkg | PS5 Binaries (*.elf, *.self, *.pkg)"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(p);
            }
        }
    }
    if let Ok(out) = std::process::Command::new("zenity")
        .args([
            "--file-selection",
            "--title=Select PS5 Binary (.elf, .self, .pkg)",
            "--file-filter=PS5 Binaries | *.elf *.self *.pkg",
        ])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(p);
            }
        }
    }
    println!("[Launcher] Install kdialog or zenity to browse files graphically, or place files in ./games/");
    None
    }
}

fn return_to_main_menu() -> ! {
    println!("[Launcher] Returning to PlayStation 5 System Launcher...");
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
    std::process::exit(0);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();

    fs::create_dir_all("./game_data")?;
    fs::create_dir_all("./save_data")?;
    fs::create_dir_all("./screenshots")?;

    let sdl_context = sdl3::init()?;
    let video_subsystem = sdl_context.video()?;
    let audio_subsystem = sdl_context.audio()?;
    hle::audio_out::init_audio_out(&audio_subsystem);

    let gamepad_subsystem = sdl_context.gamepad()?;
    let mut active_gamepad = gamepad_subsystem
        .gamepads()
        .ok()
        .and_then(|ids| ids.into_iter().next())
        .and_then(|id| gamepad_subsystem.open(id).ok());
    if let Some(ref gp) = active_gamepad {
        println!("[libScePad] Connected controller: {}", gp.name().unwrap_or_default());
    }

    let mut window = video_subsystem
        .window("ps5_emu - Vulkan 1.4 (RTX 4080 SUPER) [F1: HUD | F2: V-Sync | F11: Full | F12: Shot]", 1280, 720)
        .vulkan()
        .resizable()
        .position_centered()
        .build()?;

    let presenter = gpu::VulkanPresenter::new(&window)?;
    hle::video_out::init_video_out(presenter);

    let mut event_pump = sdl_context.event_pump()?;

    let target_arg = if args.len() >= 2 && args[1] == "--cli" {
        loader::interactive_pick_binary(None)?
    } else if args.len() < 2 {
        match run_graphical_title_picker(&mut event_pump, &mut window, Some(&gamepad_subsystem), None) {
            Some(selected) => selected,
            None => return Ok(()),
        }
    } else if Path::new(&args[1]).is_dir() {
        match run_graphical_title_picker(&mut event_pump, &mut window, Some(&gamepad_subsystem), Some(Path::new(&args[1]))) {
            Some(selected) => selected,
            None => return Ok(()),
        }
    } else {
        record_recent_title(&args[1]);
        args[1].clone()
    };

    window.set_title(&format!(
        "ps5_emu - {} - Vulkan 1.4 (RTX 4080 SUPER) [F1: HUD | F2: V-Sync | F11: Full | F12: Shot]",
        target_arg
    ))?;

    if target_arg == "--demo" {
        thread::spawn(|| {
            run_guest_video_demo();
        });
    } else {
        let binary_data = loader::load_ps5_executable(&target_arg)?;
        let elf = Elf::parse(&binary_data)?;

        let base_addr: usize = if elf.header.e_type == goblin::elf::header::ET_DYN {
            GUEST_BASE
        } else {
            0
        };

        for ph in &elf.program_headers {
            if ph.p_type != PT_LOAD {
                continue;
            }

            let seg_vaddr = base_addr + ph.p_vaddr as usize;
            let map_start = align_down(seg_vaddr, PAGE_SIZE);
            let map_end = align_up(seg_vaddr + ph.p_memsz as usize, PAGE_SIZE);
            let map_len = map_end - map_start;

            unsafe {
                #[cfg(unix)]
                let mapped = {
                    let p = libc::mmap(
                        map_start as *mut libc::c_void,
                        map_len,
                        libc::PROT_READ | libc::PROT_WRITE,
                        libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
                        -1,
                        0,
                    );
                    if p == libc::MAP_FAILED {
                        panic!("mmap failed at {:#x}: {}", map_start, std::io::Error::last_os_error());
                    }
                    p
                };
                #[cfg(target_os = "windows")]
                let mapped = win32_shim::win_alloc_fixed(map_start, map_len, true)
                    .unwrap_or_else(|| panic!("VirtualAlloc failed at {:#x}", map_start));

                let file_offset = ph.p_offset as usize;
                let file_size = ph.p_filesz as usize;
                if file_size > 0 {
                    ptr::copy_nonoverlapping(binary_data.as_ptr().add(file_offset), seg_vaddr as *mut u8, file_size);
                }

                #[cfg(unix)]
                { let prot = elf_flags_to_prot(ph.p_flags) | libc::PROT_WRITE; if libc::mprotect(mapped, map_len, prot) != 0 { return Err("mprotect failed".into()); } }
                if false {
                    panic!("mprotect failed: {}", std::io::Error::last_os_error());
                }
            }
        }

        let tls_base = unsafe {
            #[cfg(unix)]
            {
                let tls_mem = libc::mmap(GUEST_TLS_ADDR as *mut libc::c_void, GUEST_TLS_SIZE, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE, -1, 0);
                if tls_mem == libc::MAP_FAILED { panic!("Failed to allocate guest TLS block"); }
            }
            #[cfg(target_os = "windows")]
            if win32_shim::win_alloc_fixed(GUEST_TLS_ADDR, GUEST_TLS_SIZE, false).is_none() { panic!("Failed to allocate guest TLS block"); }

            let mut tcb_addr = GUEST_TLS_ADDR;
            if let Some(tls_ph) = elf.program_headers.iter().find(|ph| ph.p_type == PT_TLS) {
                let memsz = align_up(tls_ph.p_memsz as usize, 16);
                let filesz = tls_ph.p_filesz as usize;
                let offset = tls_ph.p_offset as usize;
                if filesz > 0 {
                    ptr::copy_nonoverlapping(binary_data.as_ptr().add(offset), GUEST_TLS_ADDR as *mut u8, filesz);
                }
                tcb_addr = GUEST_TLS_ADDR + memsz;
            }
            *(tcb_addr as *mut usize) = tcb_addr;
            tcb_addr
        };

        dynlib::link_sce_dynlib(&elf, &binary_data, base_addr);
        let payload_args_ptr = unsafe {
            #[cfg(unix)]
            {
                let stack_mem = libc::mmap(GUEST_STACK_ADDR as *mut libc::c_void, GUEST_STACK_SIZE, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE, -1, 0);
                if stack_mem == libc::MAP_FAILED { panic!("Failed to allocate guest stack"); }
            }
            #[cfg(target_os = "windows")]
            if win32_shim::win_alloc_fixed(GUEST_STACK_ADDR, GUEST_STACK_SIZE, false).is_none() { panic!("Failed to allocate guest stack"); }

            #[cfg(unix)]
            let stub_mem = {
                let p = libc::mmap(syscall::GUEST_DLSYM_STUB_ADDR as *mut libc::c_void, PAGE_SIZE, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE, -1, 0);
                if p == libc::MAP_FAILED { panic!("Failed to allocate guest dlsym stub"); }
                p
            };
            #[cfg(target_os = "windows")]
            let stub_mem = win32_shim::win_alloc_fixed(syscall::GUEST_DLSYM_STUB_ADDR, PAGE_SIZE, true).expect("Failed to allocate guest dlsym stub");
            let stub_bytes: [u8; 13] = [
                0xb8, 0x4f, 0x02, 0x00, 0x00,
                0x49, 0x89, 0xca,
                0x90, 0x90,
                0x0f, 0x05,
                0xc3,
            ];
            ptr::copy_nonoverlapping(stub_bytes.as_ptr(), stub_mem as *mut u8, stub_bytes.len());

            let args_addr = GUEST_STACK_ADDR + 0x1000;
            let rwpipe_addr = args_addr + 0x100;
            let rwpair_addr = args_addr + 0x110;
            let payloadout_addr = args_addr + 0x120;

            let args_words = args_addr as *mut usize;
            *args_words.add(0) = syscall::GUEST_DLSYM_STUB_ADDR;
            *args_words.add(1) = rwpipe_addr;
            *args_words.add(2) = rwpair_addr;
            *args_words.add(3) = 0;
            *args_words.add(4) = 0;
            *args_words.add(5) = payloadout_addr;
            args_addr
        };

        let resolved_entry = base_addr + elf.entry as usize;
        let stack_top = GUEST_STACK_ADDR + GUEST_STACK_SIZE - 0x108;

        thread::spawn(move || {
            syscall::install_guest_seccomp();
            println!("Jumping to guest entry point {:#x} (TLS FS={:#x})...", resolved_entry, tls_base);

            unsafe {
                syscall::activate_guest_fs(tls_base);
                asm!(
                    "mov rsp, {stack}",
                    "mov rdi, {pargs}",
                    "xor rbp, rbp",
                    "jmp {entry}",
                    stack = in(reg) stack_top,
                    pargs = in(reg) payload_args_ptr,
                    entry = in(reg) resolved_entry,
                    options(noreturn)
                );
            }
        });
    }

    let mut is_fullscreen = false;
    loop {
        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => std::process::exit(0),
                Event::KeyDown {
                    keycode: Some(Keycode::F1 | Keycode::Tab),
                    repeat: false,
                    ..
                } => {
                    gpu::hud::toggle_hud();
                }
                Event::KeyDown {
                    keycode: Some(Keycode::F2),
                    repeat: false,
                    ..
                } => {
                    hle::video_out::toggle_vsync();
                }
                Event::KeyDown {
                    keycode: Some(Keycode::F11),
                    repeat: false,
                    ..
                } => {
                    is_fullscreen = !is_fullscreen;
                    let _ = window.set_fullscreen(is_fullscreen);
                }
                Event::KeyDown {
                    keycode: Some(Keycode::F12),
                    repeat: false,
                    ..
                } => {
                    hle::video_out::request_screenshot();
                }
                Event::KeyDown {
                    keycode: Some(Keycode::Return),
                    keymod,
                    repeat: false,
                    ..
                } if keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) => {
                    is_fullscreen = !is_fullscreen;
                    let _ = window.set_fullscreen(is_fullscreen);
                }
                Event::Window {
                    win_event: WindowEvent::Resized(w, h),
                    ..
                } => {
                    if w > 0 && h > 0 {
                        hle::video_out::on_window_resized(w as u32, h as u32);
                    }
                }
                _ => {}
            }
        }

        if event_pump.keyboard_state().is_scancode_pressed(sdl3::keyboard::Scancode::Escape) {
            return_to_main_menu();
        }
        let keys: Vec<_> = event_pump
            .keyboard_state()
            .pressed_scancodes()
            .filter_map(|sc| Keycode::from_scancode(sc, Mod::NOMOD, false))
            .collect();
        hle::pad::update_from_sdl(active_gamepad.as_mut(), &keys);

        thread::sleep(Duration::from_millis(8));
    }
}
