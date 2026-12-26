use crate::syscall::HostFsGuard;
use sdl3::gamepad::{Button, Gamepad};
use sdl3::keyboard::Keycode;
use std::collections::HashMap;
use std::ptr;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ScePadData {
    pub buttons: u32,
    pub lx: u8,
    pub ly: u8,
    pub rx: u8,
    pub ry: u8,
    pub l2: u8,
    pub r2: u8,
    pub _pad: [u8; 2],
    pub quat: [f32; 4],
    pub acc: [f32; 3],
    pub gyro: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ScePadVibrationParam {
    pub large_motor: u8,
    pub small_motor: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ScePadLightBarParam {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub _pad: u8,
}

static PAD_STATE: OnceLock<Mutex<ScePadData>> = OnceLock::new();
static RUMBLE_LARGE: AtomicU8 = AtomicU8::new(0);
static RUMBLE_SMALL: AtomicU8 = AtomicU8::new(0);
static RUMBLE_DIRTY: AtomicU8 = AtomicU8::new(0);
static LIGHTBAR_RGB: AtomicU32 = AtomicU32::new(0x0018_68FF);
static LIGHTBAR_DIRTY: AtomicU8 = AtomicU8::new(0);

fn pad_state() -> &'static Mutex<ScePadData> {
    PAD_STATE.get_or_init(|| {
        Mutex::new(ScePadData {
            buttons: 0,
            lx: 128,
            ly: 128,
            rx: 128,
            ry: 128,
            l2: 0,
            r2: 0,
            _pad: [0; 2],
            quat: [0.0, 0.0, 0.0, 1.0],
            acc: [0.0, 0.0, 0.0],
            gyro: [0.0, 0.0, 0.0],
        })
    })
}

pub fn update_from_sdl(gamepad: Option<&mut Gamepad>, keys: &[Keycode]) {
    let mut buttons: u32 = 0;
    let mut lx: u8 = 128;
    let mut ly: u8 = 128;
    let mut rx: u8 = 128;
    let mut ry: u8 = 128;
    let mut l2: u8 = 0;
    let mut r2: u8 = 0;

    if let Some(gp) = gamepad {
        if gp.button(Button::South) { buttons |= 0x0000_4000; }
        if gp.button(Button::East)  { buttons |= 0x0000_2000; }
        if gp.button(Button::West)  { buttons |= 0x0000_8000; }
        if gp.button(Button::North) { buttons |= 0x0000_1000; }
        if gp.button(Button::DPadUp)    { buttons |= 0x0000_0010; }
        if gp.button(Button::DPadRight) { buttons |= 0x0000_0020; }
        if gp.button(Button::DPadDown)  { buttons |= 0x0000_0040; }
        if gp.button(Button::DPadLeft)  { buttons |= 0x0000_0080; }
        if gp.button(Button::LeftShoulder)  { buttons |= 0x0000_0400; }
        if gp.button(Button::RightShoulder) { buttons |= 0x0000_0800; }
        if gp.button(Button::Start) { buttons |= 0x0000_0008; }

        let cal = cal_state().lock().unwrap().clone();
        if cal.family == ControllerFamily::Nintendo && cal.special_mode == 1 {
            buttons &= !(0x0000_F000);
            if gp.button(Button::East)  { buttons |= 0x0000_4000; }
            if gp.button(Button::South) { buttons |= 0x0000_2000; }
            if gp.button(Button::North) { buttons |= 0x0000_8000; }
            if gp.button(Button::West)  { buttons |= 0x0000_1000; }
        }
        let dz = (cal.deadzone_pct as i32) * 327;
        let apply_cal = |raw: i16, off: i32| -> u8 {
            let v = (raw as i32 - off).clamp(-32768, 32767);
            let clean = if v.abs() < dz { 0 } else { v };
            ((clean + 32768) >> 8).clamp(0, 255) as u8
        };
        lx = apply_cal(gp.axis(sdl3::gamepad::Axis::LeftX), cal.offset_lx);
        ly = apply_cal(gp.axis(sdl3::gamepad::Axis::LeftY), cal.offset_ly);
        rx = apply_cal(gp.axis(sdl3::gamepad::Axis::RightX), cal.offset_rx);
        ry = apply_cal(gp.axis(sdl3::gamepad::Axis::RightY), cal.offset_ry);

        let trig_l = gp.axis(sdl3::gamepad::Axis::TriggerLeft);
        let trig_r = gp.axis(sdl3::gamepad::Axis::TriggerRight);
        l2 = (trig_l >> 7).clamp(0, 255) as u8;
        r2 = (trig_r >> 7).clamp(0, 255) as u8;

        if RUMBLE_DIRTY.swap(0, Ordering::SeqCst) != 0 {
            let low = (RUMBLE_LARGE.load(Ordering::Relaxed) as u16) * 257;
            let high = (RUMBLE_SMALL.load(Ordering::Relaxed) as u16) * 257;
            let _ = gp.set_rumble(low, high, 250);
        }
        if LIGHTBAR_DIRTY.swap(0, Ordering::SeqCst) != 0 {
            let rgb = LIGHTBAR_RGB.load(Ordering::Relaxed);
            let r = ((rgb >> 16) & 0xFF) as u8;
            let g = ((rgb >> 8) & 0xFF) as u8;
            let b = (rgb & 0xFF) as u8;
            let _ = gp.set_led(r, g, b);
        }
    }

    for &k in keys {
        match k {
            Keycode::Up | Keycode::W    => buttons |= 0x0000_0010,
            Keycode::Right | Keycode::D => buttons |= 0x0000_0020,
            Keycode::Down | Keycode::S  => buttons |= 0x0000_0040,
            Keycode::Left | Keycode::A  => buttons |= 0x0000_0080,
            Keycode::Z | Keycode::Space => buttons |= 0x0000_4000,
            Keycode::X                  => buttons |= 0x0000_2000,
            Keycode::C                  => buttons |= 0x0000_8000,
            Keycode::V                  => buttons |= 0x0000_1000,
            Keycode::Return             => buttons |= 0x0000_0008,
            _ => {}
        }
    }

    if let Ok(mut st) = pad_state().lock() {
        st.buttons = buttons;
        st.lx = lx;
        st.ly = ly;
        st.rx = rx;
        st.ry = ry;
        st.l2 = l2;
        st.r2 = r2;
    }
}

extern "C" fn sce_pad_init() -> i32 {
    let _guard = HostFsGuard::enter();
    0
}

extern "C" fn sce_pad_open(_user_id: i32, _type: i32, _index: i32, _param: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    1
}

extern "C" fn sce_pad_close(_handle: i32) -> i32 {
    0
}

extern "C" fn sce_pad_read_state(_handle: i32, data: *mut ScePadData) -> i32 {
    if !data.is_null() {
        if let Ok(st) = pad_state().lock() {
            unsafe {
                ptr::write(data, *st);
            }
        }
    }
    0
}

extern "C" fn sce_pad_read(_handle: i32, data: *mut ScePadData, num: i32) -> i32 {
    if num <= 0 || data.is_null() {
        return 0;
    }
    sce_pad_read_state(_handle, data);
    1
}

extern "C" fn sce_pad_set_vibration(_handle: i32, param: *const ScePadVibrationParam) -> i32 {
    let _guard = HostFsGuard::enter();
    if !param.is_null() {
        let p = unsafe { *param };
        RUMBLE_LARGE.store(p.large_motor, Ordering::SeqCst);
        RUMBLE_SMALL.store(p.small_motor, Ordering::SeqCst);
        RUMBLE_DIRTY.store(1, Ordering::SeqCst);
    }
    0
}

extern "C" fn sce_pad_set_light_bar(_handle: i32, param: *const ScePadLightBarParam) -> i32 {
    let _guard = HostFsGuard::enter();
    if !param.is_null() {
        let p = unsafe { *param };
        let rgb = ((p.r as u32) << 16) | ((p.g as u32) << 8) | (p.b as u32);
        LIGHTBAR_RGB.store(rgb, Ordering::SeqCst);
        LIGHTBAR_DIRTY.store(1, Ordering::SeqCst);
    }
    0
}

extern "C" fn sce_pad_reset_light_bar(_handle: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    LIGHTBAR_RGB.store(0x0018_68FF, Ordering::SeqCst);
    LIGHTBAR_DIRTY.store(1, Ordering::SeqCst);
    0
}

extern "C" fn sce_pad_set_trigger_effect(_handle: i32, _param: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("scePadInit", sce_pad_init as *const () as usize);
    handlers.insert("scePadOpen", sce_pad_open as *const () as usize);
    handlers.insert("scePadClose", sce_pad_close as *const () as usize);
    handlers.insert("scePadReadState", sce_pad_read_state as *const () as usize);
    handlers.insert("scePadRead", sce_pad_read as *const () as usize);
    handlers.insert("scePadSetVibration", sce_pad_set_vibration as *const () as usize);
    handlers.insert("scePadSetLightBar", sce_pad_set_light_bar as *const () as usize);
    handlers.insert("scePadResetLightBar", sce_pad_reset_light_bar as *const () as usize);
    handlers.insert("scePadSetTriggerEffect", sce_pad_set_trigger_effect as *const () as usize);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ControllerFamily {
    DualSense,
    DualShock4,
    Xbox,
    Nintendo,
    Generic,
    None,
}

#[derive(Clone, Debug)]
pub struct ControllerCalState {
    pub name: String,
    pub transport: String,
    pub family: ControllerFamily,
    pub raw_lx: i16,
    pub raw_ly: i16,
    pub raw_rx: i16,
    pub raw_ry: i16,
    pub raw_l2: i16,
    pub raw_r2: i16,
    pub offset_lx: i32,
    pub offset_ly: i32,
    pub offset_rx: i32,
    pub offset_ry: i32,
    pub deadzone_pct: u8,
    pub special_mode: u8,
    pub custom_rgb: u32,
    pub active_buttons: String,
}

static CAL_STATE: OnceLock<Mutex<ControllerCalState>> = OnceLock::new();

pub fn cal_state() -> &'static Mutex<ControllerCalState> {
    CAL_STATE.get_or_init(|| {
        let mut st = ControllerCalState {
            name: "NO CONTROLLER DETECTED".to_string(),
            transport: "USB / BLUETOOTH READY".to_string(),
            family: ControllerFamily::None,
            raw_lx: 0,
            raw_ly: 0,
            raw_rx: 0,
            raw_ry: 0,
            raw_l2: 0,
            raw_r2: 0,
            offset_lx: 0,
            offset_ly: 0,
            offset_rx: 0,
            offset_ry: 0,
            deadzone_pct: 10,
            special_mode: 0,
            custom_rgb: 0x0018_68FF,
            active_buttons: "NONE".to_string(),
        };
        if let Ok(txt) = std::fs::read_to_string("./save_data/controller_cal.txt") {
            let vals: Vec<i32> = txt.split_whitespace().filter_map(|s| s.parse().ok()).collect();
            if vals.len() >= 6 {
                st.offset_lx = vals[0];
                st.offset_ly = vals[1];
                st.offset_rx = vals[2];
                st.offset_ry = vals[3];
                st.deadzone_pct = vals[4].clamp(0, 35) as u8;
                st.special_mode = vals[5].clamp(0, 2) as u8;
                if vals.len() >= 7 { st.custom_rgb = (vals[6] as u32) & 0x00FF_FFFF; LIGHTBAR_RGB.store(st.custom_rgb, Ordering::SeqCst); LIGHTBAR_DIRTY.store(1, Ordering::SeqCst); }
            }
        }
        Mutex::new(st)
    })
}

fn save_cal_to_disk(st: &ControllerCalState) {
    let _ = std::fs::create_dir_all("./save_data");
    let data = format!(
        "{} {} {} {} {} {} {}
",
        st.offset_lx, st.offset_ly, st.offset_rx, st.offset_ry, st.deadzone_pct, st.special_mode, st.custom_rgb
    );
    let _ = std::fs::write("./save_data/controller_cal.txt", data);
}

fn detect_linux_transport(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.contains("bluetooth") || lower.contains("wireless") {
        return "BLUETOOTH HID".to_string();
    }
    if let Ok(entries) = std::fs::read_dir("/sys/class/input") {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name().and_then(|n| n.to_str()).unwrap_or("").starts_with("js") {
                if let Ok(uniq) = std::fs::read_to_string(p.join("device/uniq")) {
                    if uniq.trim().contains(':') {
                        return "BLUETOOTH HID".to_string();
                    }
                }
                if p.join("device/phys").exists() {
                    if let Ok(phys) = std::fs::read_to_string(p.join("device/phys")) {
                        if phys.to_ascii_lowercase().contains("usb") {
                            return "USB WIRED".to_string();
                        }
                    }
                }
            }
        }
    }
    "USB / HID".to_string()
}

pub fn update_calibration_telemetry(gp_opt: Option<&mut Gamepad>) {
    let mut st = cal_state().lock().unwrap();
    if let Some(gp) = gp_opt {
        let name = gp.name().unwrap_or_else(|| "HID GAMEPAD".to_string());
        let upper = name.to_ascii_uppercase();
        st.family = if upper.contains("DUALSENSE") || upper.contains("PS5") {
            ControllerFamily::DualSense
        } else if upper.contains("DUALSHOCK") || upper.contains("PS4") || upper.contains("SONY") {
            ControllerFamily::DualShock4
        } else if upper.contains("XBOX") || upper.contains("MICROSOFT") || upper.contains("X-BOX") {
            ControllerFamily::Xbox
        } else if upper.contains("NINTENDO") || upper.contains("SWITCH") || upper.contains("PRO CONTROLLER") || upper.contains("JOY-CON") {
            ControllerFamily::Nintendo
        } else {
            ControllerFamily::Generic
        };
        st.transport = detect_linux_transport(&name);
        st.name = upper;
        st.raw_lx = gp.axis(sdl3::gamepad::Axis::LeftX);
        st.raw_ly = gp.axis(sdl3::gamepad::Axis::LeftY);
        st.raw_rx = gp.axis(sdl3::gamepad::Axis::RightX);
        st.raw_ry = gp.axis(sdl3::gamepad::Axis::RightY);
        st.raw_l2 = gp.axis(sdl3::gamepad::Axis::TriggerLeft);
        st.raw_r2 = gp.axis(sdl3::gamepad::Axis::TriggerRight);

        let mut btns = Vec::new();
        if gp.button(Button::South) { btns.push("CROSS/A"); }
        if gp.button(Button::East) { btns.push("CIRCLE/B"); }
        if gp.button(Button::West) { btns.push("SQUARE/X"); }
        if gp.button(Button::North) { btns.push("TRIANGLE/Y"); }
        if gp.button(Button::LeftShoulder) { btns.push("L1"); }
        if gp.button(Button::RightShoulder) { btns.push("R1"); }
        if gp.button(Button::Start) { btns.push("OPTIONS"); }
        st.active_buttons = if btns.is_empty() { "NONE".to_string() } else { btns.join(" + ") };
    } else {
        st.name = "NO CONTROLLER CONNECTED".to_string();
        st.transport = "CONNECT USB OR BLUETOOTH".to_string();
        st.family = ControllerFamily::None;
        st.raw_lx = 0;
        st.raw_ly = 0;
        st.raw_rx = 0;
        st.raw_ry = 0;
        st.raw_l2 = 0;
        st.raw_r2 = 0;
        st.active_buttons = "KEYBOARD FALLBACK".to_string();
    }
}

pub fn get_calibration_snapshot() -> ControllerCalState {
    cal_state().lock().unwrap().clone()
}

pub fn calibrate_center_now() {
    let mut st = cal_state().lock().unwrap();
    st.offset_lx = st.raw_lx as i32;
    st.offset_ly = st.raw_ly as i32;
    st.offset_rx = st.raw_rx as i32;
    st.offset_ry = st.raw_ry as i32;
    save_cal_to_disk(&st);
    println!("[Pad Calib] Centered sticks: L=({}, {}), R=({}, {})", st.offset_lx, st.offset_ly, st.offset_rx, st.offset_ry);
}

pub fn cycle_deadzone() {
    let mut st = cal_state().lock().unwrap();
    st.deadzone_pct = match st.deadzone_pct {
        5 => 10,
        10 => 15,
        15 => 20,
        _ => 5,
    };
    save_cal_to_disk(&st);
}

pub fn cycle_controller_special_mode() {
    let mut st = cal_state().lock().unwrap();
    st.special_mode = (st.special_mode + 1) % 3;
    if st.family == ControllerFamily::DualShock4 || st.family == ControllerFamily::DualSense {
        let rgb = match st.special_mode {
            0 => 0x0018_68FF,
            1 => 0x0020_E888,
            _ => 0x00FF_6820,
        };
        LIGHTBAR_RGB.store(rgb, Ordering::SeqCst);
        LIGHTBAR_DIRTY.store(1, Ordering::SeqCst);
    }
    save_cal_to_disk(&st);
}

pub fn trigger_test_rumble() {
    RUMBLE_LARGE.store(190, Ordering::SeqCst);
    RUMBLE_SMALL.store(190, Ordering::SeqCst);
    RUMBLE_DIRTY.store(1, Ordering::SeqCst);
}

pub const RGB_PALETTE: [u32; 18] = [
    0xFF0022, 0xFF4500, 0xFF8C00, 0xFFD700, 0x9ACD32, 0x00E640,
    0x00FA9A, 0x00E5FF, 0x0088FF, 0x1868FF, 0x4B0082, 0x8A2BE2,
    0xD500F9, 0xFF1493, 0xFF69B4, 0xFFFFFF, 0x88AACC, 0x000000,
];

pub fn set_custom_lightbar_rgb(rgb: u32) {
    let clean = rgb & 0x00FF_FFFF;
    let mut st = cal_state().lock().unwrap();
    st.custom_rgb = clean;
    LIGHTBAR_RGB.store(clean, Ordering::SeqCst);
    LIGHTBAR_DIRTY.store(1, Ordering::SeqCst);
    save_cal_to_disk(&st);
}

pub fn step_lightbar_palette(delta: isize) {
    let cur = cal_state().lock().unwrap().custom_rgb;
    let idx = RGB_PALETTE.iter().position(|&c| c == cur).unwrap_or(9) as isize;
    let next = (idx + delta).rem_euclid(RGB_PALETTE.len() as isize) as usize;
    set_custom_lightbar_rgb(RGB_PALETTE[next]);
}

pub fn take_pending_led() -> Option<(u8, u8, u8)> {
    if LIGHTBAR_DIRTY.swap(0, Ordering::SeqCst) != 0 {
        let rgb = LIGHTBAR_RGB.load(Ordering::SeqCst);
        Some((((rgb >> 16) & 0xFF) as u8, ((rgb >> 8) & 0xFF) as u8, (rgb & 0xFF) as u8))
    } else {
        None
    }
}

pub fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> u32 {
    let h = ((h_deg % 360.0) + 360.0) % 360.0;
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

pub fn pick_spectrum_uv(u: f32, v: f32) {
    let u_c = u.clamp(0.0, 1.0);
    let v_c = v.clamp(0.0, 1.0);
    let rgb = if u_c > 0.92 {
        // Rightmost strip: pure white -> neutral -> off
        let b = ((1.0 - v_c) * 255.0).round().clamp(0.0, 255.0) as u32;
        (b << 16) | (b << 8) | b
    } else {
        let hue = (u_c / 0.92) * 360.0;
        let sat = if v_c < 0.35 { 0.35 + (v_c / 0.35) * 0.65 } else { 1.0 };
        let val = if v_c > 0.65 { 1.0 - ((v_c - 0.65) / 0.35) * 0.65 } else { 1.0 };
        hsv_to_rgb(hue, sat, val)
    };
    set_custom_lightbar_rgb(rgb);
}
