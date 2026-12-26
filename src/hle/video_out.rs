use crate::gpu::pm4::{BoundTexture, IndexedDraw, RenderTargetConfig};
use crate::gpu::VulkanPresenter;
use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

struct VideoOutState {
    presenter: Option<VulkanPresenter>,
    buffers: [usize; 16],
    width: u32,
    height: u32,
    flip_count: u64,
}

static VIDEO_STATE: OnceLock<Mutex<VideoOutState>> = OnceLock::new();

pub fn init_video_out(presenter: VulkanPresenter) {
    let _ = VIDEO_STATE.set(Mutex::new(VideoOutState {
        presenter: Some(presenter),
        buffers: [0; 16],
        width: 1280,
        height: 720,
        flip_count: 0,
    }));
}

pub fn on_window_resized(width: u32, height: u32) {
    if width == 0 || height == 0 {
        return;
    }
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(state) = lock.lock() {
            if let Some(ref presenter) = state.presenter {
                presenter.resize(width, height);
            }
        }
    }
}

pub fn toggle_vsync() {
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(state) = lock.lock() {
            if let Some(ref presenter) = state.presenter {
                presenter.toggle_vsync();
            }
        }
    }
}

pub fn request_screenshot() {
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(state) = lock.lock() {
            if let Some(ref presenter) = state.presenter {
                presenter.request_screenshot();
            }
        }
    }
}

pub fn submit_compute_dispatch(
    cs_spirv: &[u32],
    dim_x: u32,
    dim_y: u32,
    dim_z: u32,
    buf_ptr: *mut u8,
    byte_len: usize,
) {
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(state) = lock.lock() {
            if let Some(ref presenter) = state.presenter {
                presenter.dispatch_compute_spirv(cs_spirv, dim_x, dim_y, dim_z, buf_ptr, byte_len);
            }
        }
    }
}

pub fn render_launcher_frame(items: &[(String, String)], selected_idx: usize, scroll_pos: f32, play_focused: bool, focus_dots: bool, menu_open: bool, menu_focused: bool, menu_idx: usize, menu_items: &[(String, String)], calib_open: bool, calib_idx: usize, keymap_open: bool, keymap_idx: usize, keymap_waiting: bool, keymap_nordic: bool, keymap_binds: &[(String, String)], gear_open: bool, gear_focused: bool, gear_idx: usize, fps_typing: bool, fps_buf: &str, is_fullscreen: bool, audio_enabled: bool) {
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(state) = lock.lock() {
            if let Some(ref presenter) = state.presenter {
                presenter.draw_launcher_ui(items, selected_idx, scroll_pos, play_focused, focus_dots, menu_open, menu_focused, menu_idx, menu_items, calib_open, calib_idx, keymap_open, keymap_idx, keymap_waiting, keymap_nordic, keymap_binds, gear_open, gear_focused, gear_idx, fps_typing, fps_buf, is_fullscreen, audio_enabled);
            }
        }
    }
}

pub fn present_frame(pixels: *const u8, width: u32, height: u32) {
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(state) = lock.lock() {
            if let Some(ref presenter) = state.presenter {
                presenter.present_framebuffer(pixels, width, height);
            }
        }
    }
}

pub fn submit_3d_draw(
    vs_spirv: &[u32],
    ps_spirv: &[u32],
    vertex_count: u32,
    vertex_ptr: *const f32,
    mvp: &[f32; 16],
    texture: BoundTexture,
    indexed: Option<IndexedDraw>,
    alpha_blend: bool,
    rtt: RenderTargetConfig,
) {
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(state) = lock.lock() {
            if let Some(ref presenter) = state.presenter {
                presenter.draw_3d_spirv(
                    vs_spirv,
                    ps_spirv,
                    vertex_count,
                    vertex_ptr,
                    mvp,
                    texture,
                    indexed,
                    alpha_blend,
                    rtt,
                );
            }
        }
    }
}

extern "C" fn sce_video_out_open(_user_id: i32, _bus_type: i32, _index: i32, _param: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    println!("[libSceVideoOut] sceVideoOutOpen() -> handle 1");
    1
}

extern "C" fn sce_video_out_close(_handle: i32) -> i32 {
    0
}

extern "C" fn sce_video_out_register_buffers(
    _handle: i32,
    start_index: i32,
    addresses: *const usize,
    buffer_num: i32,
    _attr: usize,
) -> i32 {
    let _guard = HostFsGuard::enter();
    if addresses.is_null() || start_index < 0 || buffer_num <= 0 {
        return -2146500606;
    }

    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(mut state) = lock.lock() {
            for i in 0..(buffer_num as usize) {
                let idx = (start_index as usize) + i;
                if idx < 16 {
                    let addr = unsafe { *addresses.add(i) };
                    state.buffers[idx] = addr;
                    println!("[libSceVideoOut] Registered framebuffer[{}] at {:#x}", idx, addr);
                }
            }
        }
    }
    0
}

extern "C" fn sce_video_out_submit_flip(
    _handle: i32,
    buffer_index: i32,
    _flip_mode: i32,
    _flip_arg: i64,
) -> i32 {
    let _guard = HostFsGuard::enter();
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(mut state) = lock.lock() {
            let idx = (buffer_index as usize) & 0xF;
            let fb_addr = state.buffers[idx];
            let w = state.width;
            let h = state.height;
            state.flip_count += 1;
            if fb_addr != 0 {
                if let Some(ref presenter) = state.presenter {
                    presenter.present_framebuffer(fb_addr as *const u8, w, h);
                }
            }
        }
    }
    0
}

extern "C" fn sce_video_out_get_flip_status(_handle: i32, status_out: *mut u64) -> i32 {
    if !status_out.is_null() {
        if let Some(lock) = VIDEO_STATE.get() {
            if let Ok(state) = lock.lock() {
                unsafe {
                    *status_out = state.flip_count;
                }
            }
        }
    }
    0
}

pub fn current_flip_count() -> u64 {
    if let Some(lock) = VIDEO_STATE.get() {
        if let Ok(state) = lock.lock() {
            return state.flip_count;
        }
    }
    0
}

pub fn submit_flip_internal(handle: i32, buffer_index: i32, flip_mode: i32, flip_arg: i64) -> i32 {
    sce_video_out_submit_flip(handle, buffer_index, flip_mode, flip_arg)
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceVideoOutOpen", sce_video_out_open as *const () as usize);
    handlers.insert("sceVideoOutClose", sce_video_out_close as *const () as usize);
    handlers.insert("sceVideoOutRegisterBuffers", sce_video_out_register_buffers as *const () as usize);
    handlers.insert("sceVideoOutSubmitFlip", sce_video_out_submit_flip as *const () as usize);
    handlers.insert("sceVideoOutGetFlipStatus", sce_video_out_get_flip_status as *const () as usize);
}
