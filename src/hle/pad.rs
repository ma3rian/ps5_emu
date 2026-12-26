use crate::syscall::HostFsGuard;
use sdl3::gamepad::{Axis, Button, Gamepad};
use sdl3::keyboard::Keycode;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

static PAD_BUTTONS: AtomicU32 = AtomicU32::new(0);
static PAD_LX: AtomicU8 = AtomicU8::new(128);
static PAD_LY: AtomicU8 = AtomicU8::new(128);
static PAD_RX: AtomicU8 = AtomicU8::new(128);
static PAD_RY: AtomicU8 = AtomicU8::new(128);
static PAD_L2: AtomicU8 = AtomicU8::new(0);
static PAD_R2: AtomicU8 = AtomicU8::new(0);

#[repr(C)]
pub struct ScePadData {
    pub buttons: u32,
    pub lx: u8,
    pub ly: u8,
    pub rx: u8,
    pub ry: u8,
    pub l2: u8,
    pub r2: u8,
    pub pad: [u8; 2],
    pub orientation: [f32; 4],
    pub acceleration: [f32; 3],
    pub angular_velocity: [f32; 3],
}

pub fn update_from_sdl(gamepad: Option<&Gamepad>, keys: &[Keycode]) {
    let mut btns: u32 = 0;
    let mut lx: u8 = 128;
    let mut ly: u8 = 128;
    let mut rx: u8 = 128;
    let mut ry: u8 = 128;
    let mut l2: u8 = 0;
    let mut r2: u8 = 0;

    if let Some(gp) = gamepad {
        if gp.button(Button::South) { btns |= 0x0000_4000; }
        if gp.button(Button::East)  { btns |= 0x0000_2000; }
        if gp.button(Button::West)  { btns |= 0x0000_8000; }
        if gp.button(Button::North) { btns |= 0x0000_1000; }
        if gp.button(Button::DPadUp)    { btns |= 0x0000_0010; }
        if gp.button(Button::DPadRight) { btns |= 0x0000_0020; }
        if gp.button(Button::DPadDown)  { btns |= 0x0000_0040; }
        if gp.button(Button::DPadLeft)  { btns |= 0x0000_0080; }
        if gp.button(Button::LeftShoulder)  { btns |= 0x0000_0400; }
        if gp.button(Button::RightShoulder) { btns |= 0x0000_0800; }
        if gp.button(Button::Start) { btns |= 0x0000_0008; }
        if gp.button(Button::Back)  { btns |= 0x0010_0000; }

        lx = ((gp.axis(Axis::LeftX) as i32 + 32768) >> 8) as u8;
        ly = ((gp.axis(Axis::LeftY) as i32 + 32768) >> 8) as u8;
        rx = ((gp.axis(Axis::RightX) as i32 + 32768) >> 8) as u8;
        ry = ((gp.axis(Axis::RightY) as i32 + 32768) >> 8) as u8;
        l2 = (gp.axis(Axis::TriggerLeft).max(0) >> 7) as u8;
        r2 = (gp.axis(Axis::TriggerRight).max(0) >> 7) as u8;
    }

    for k in keys {
        match *k {
            Keycode::Up | Keycode::W    => btns |= 0x0000_0010,
            Keycode::Right | Keycode::D => btns |= 0x0000_0020,
            Keycode::Down | Keycode::S  => btns |= 0x0000_0040,
            Keycode::Left | Keycode::A  => btns |= 0x0000_0080,
            Keycode::Return | Keycode::Z => btns |= 0x0000_4000,
            Keycode::Escape | Keycode::X => btns |= 0x0000_2000,
            Keycode::Space => btns |= 0x0000_0008,
            _ => {}
        }
    }

    PAD_BUTTONS.store(btns, Ordering::Relaxed);
    PAD_LX.store(lx, Ordering::Relaxed);
    PAD_LY.store(ly, Ordering::Relaxed);
    PAD_RX.store(rx, Ordering::Relaxed);
    PAD_RY.store(ry, Ordering::Relaxed);
    PAD_L2.store(l2, Ordering::Relaxed);
    PAD_R2.store(r2, Ordering::Relaxed);
}

extern "C" fn sce_pad_init() -> i32 {
    let _guard = HostFsGuard::enter();
    println!("[libScePad] scePadInit() -> SCE_OK");
    0
}

extern "C" fn sce_pad_open(_user_id: i32, _type: i32, _index: i32, _param: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    println!("[libScePad] scePadOpen() -> handle 1");
    1
}

extern "C" fn sce_pad_close(_handle: i32) -> i32 {
    0
}

extern "C" fn sce_pad_read_state(_handle: i32, data: *mut ScePadData) -> i32 {
    if data.is_null() {
        return -2146500606;
    }
    unsafe {
        (*data).buttons = PAD_BUTTONS.load(Ordering::Relaxed);
        (*data).lx = PAD_LX.load(Ordering::Relaxed);
        (*data).ly = PAD_LY.load(Ordering::Relaxed);
        (*data).rx = PAD_RX.load(Ordering::Relaxed);
        (*data).ry = PAD_RY.load(Ordering::Relaxed);
        (*data).l2 = PAD_L2.load(Ordering::Relaxed);
        (*data).r2 = PAD_R2.load(Ordering::Relaxed);
        (*data).orientation = [0.0, 0.0, 0.0, 1.0];
    }
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("scePadInit", sce_pad_init as *const () as usize);
    handlers.insert("scePadOpen", sce_pad_open as *const () as usize);
    handlers.insert("scePadClose", sce_pad_close as *const () as usize);
    handlers.insert("scePadReadState", sce_pad_read_state as *const () as usize);
}
