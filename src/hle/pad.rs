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

        let ax_lx = gp.axis(sdl3::gamepad::Axis::LeftX);
        let ax_ly = gp.axis(sdl3::gamepad::Axis::LeftY);
        let ax_rx = gp.axis(sdl3::gamepad::Axis::RightX);
        let ax_ry = gp.axis(sdl3::gamepad::Axis::RightY);
        lx = ((ax_lx as i32 + 32768) >> 8).clamp(0, 255) as u8;
        ly = ((ax_ly as i32 + 32768) >> 8).clamp(0, 255) as u8;
        rx = ((ax_rx as i32 + 32768) >> 8).clamp(0, 255) as u8;
        ry = ((ax_ry as i32 + 32768) >> 8).clamp(0, 255) as u8;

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
