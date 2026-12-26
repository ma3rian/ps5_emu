use crate::gpu::pm4::GpuContextState;
use crate::hle::video_out;
use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

static GPU_CTX: OnceLock<Mutex<GpuContextState>> = OnceLock::new();

fn with_gpu<F: FnOnce(&mut GpuContextState)>(f: F) {
    let lock = GPU_CTX.get_or_init(|| Mutex::new(GpuContextState::new()));
    if let Ok(mut state) = lock.lock() {
        f(&mut state);
    }
}

extern "C" fn sce_gnm_submit_command_buffers(
    count: u32,
    dcb_gpu_addrs: *const *const u32,
    dcb_sizes_in_bytes: *const u32,
    _ccb_gpu_addrs: *const *const u32,
    _ccb_sizes_in_bytes: *const u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    if dcb_gpu_addrs.is_null() || dcb_sizes_in_bytes.is_null() {
        return -2146500606;
    }

    with_gpu(|gpu| {
        for i in 0..(count as usize) {
            let cmd_ptr = unsafe { *dcb_gpu_addrs.add(i) };
            let cmd_size = unsafe { *dcb_sizes_in_bytes.add(i) };
            gpu.process_command_buffer(cmd_ptr, cmd_size);
        }
    });
    0
}

extern "C" fn sce_gnm_submit_and_flip_command_buffers(
    count: u32,
    dcb_gpu_addrs: *const *const u32,
    dcb_sizes_in_bytes: *const u32,
    ccb_gpu_addrs: *const *const u32,
    ccb_sizes_in_bytes: *const u32,
    video_out_handle: i32,
    rt_index: i32,
    flip_mode: i32,
    flip_arg: i64,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let res = sce_gnm_submit_command_buffers(
        count,
        dcb_gpu_addrs,
        dcb_sizes_in_bytes,
        ccb_gpu_addrs,
        ccb_sizes_in_bytes,
    );
    if res == 0 {
        video_out::submit_flip_internal(video_out_handle, rt_index, flip_mode, flip_arg);
    }
    res
}

extern "C" fn sce_gnm_submit_done() -> i32 {
    0
}

extern "C" fn sce_gnm_flush_garlic() -> i32 {
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceGnmSubmitCommandBuffers", sce_gnm_submit_command_buffers as *const () as usize);
    handlers.insert("sceGnmSubmitAndFlipCommandBuffers", sce_gnm_submit_and_flip_command_buffers as *const () as usize);
    handlers.insert("sceGnmSubmitDone", sce_gnm_submit_done as *const () as usize);
    handlers.insert("sceGnmFlushGarlic", sce_gnm_flush_garlic as *const () as usize);
}
