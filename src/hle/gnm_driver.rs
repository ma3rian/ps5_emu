use crate::gpu::pm4::process_pm4_command_buffer;
use crate::syscall::HostFsGuard;
use std::collections::HashMap;

extern "C" fn sce_gnm_submit_command_buffers(
    count: u32,
    dcb_gpu_addrs: *const *const u32,
    dcb_sizes_in_bytes: *const u32,
    _ccb_gpu_addrs: *const *const u32,
    _ccb_sizes_in_bytes: *const u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    if dcb_gpu_addrs.is_null() || dcb_sizes_in_bytes.is_null() {
        return -2146435070;
    }

    unsafe {
        for i in 0..(count as usize) {
            let dcb_ptr = *dcb_gpu_addrs.add(i);
            let dcb_size = *dcb_sizes_in_bytes.add(i);
            process_pm4_command_buffer(dcb_ptr, dcb_size);
        }
    }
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
    if res != 0 {
        return res;
    }
    crate::hle::video_out::submit_flip_internal(video_out_handle, rt_index, flip_mode, flip_arg)
}

extern "C" fn sce_gnm_are_submits_allowed() -> i32 {
    1
}

extern "C" fn sce_gnm_flush_garlic() -> i32 {
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert(
        "sceGnmSubmitCommandBuffers",
        sce_gnm_submit_command_buffers as *const () as usize,
    );
    handlers.insert(
        "sceGnmSubmitAndFlipCommandBuffers",
        sce_gnm_submit_and_flip_command_buffers as *const () as usize,
    );
    handlers.insert(
        "sceGnmAreSubmitsAllowed",
        sce_gnm_are_submits_allowed as *const () as usize,
    );
    handlers.insert("sceGnmFlushGarlic", sce_gnm_flush_garlic as *const () as usize);
}
