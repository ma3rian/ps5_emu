use crate::gpu::pm4::process_pm4_command_buffer;
use crate::hle::video_out;
use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

enum GnmWorkItem {
    SubmitDcb {
        words: Vec<u32>,
        seq: u64,
    },
    Flip {
        video_out_handle: i32,
        rt_index: i32,
        flip_mode: i32,
        flip_arg: i64,
        seq: u64,
    },
}

static GNM_QUEUE_TX: OnceLock<Sender<GnmWorkItem>> = OnceLock::new();
static SUBMITTED_SEQ: AtomicU64 = AtomicU64::new(0);
static COMPLETED_SEQ: AtomicU64 = AtomicU64::new(0);

fn gnm_worker_tx() -> &'static Sender<GnmWorkItem> {
    GNM_QUEUE_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<GnmWorkItem>();
        thread::spawn(move || {
            while let Ok(item) = rx.recv() {
                match item {
                    GnmWorkItem::SubmitDcb { words, seq } => {
                        let byte_len = (words.len() * 4) as u32;
                        process_pm4_command_buffer(words.as_ptr(), byte_len);
                        COMPLETED_SEQ.store(seq, Ordering::Release);
                    }
                    GnmWorkItem::Flip {
                        video_out_handle,
                        rt_index,
                        flip_mode,
                        flip_arg,
                        seq,
                    } => {
                        video_out::submit_flip_internal(
                            video_out_handle,
                            rt_index,
                            flip_mode,
                            flip_arg,
                        );
                        COMPLETED_SEQ.store(seq, Ordering::Release);
                    }
                }
            }
        });
        println!("[libSceGnmDriver] Spawned asynchronous Gnm PM4 GPU worker thread");
        tx
    })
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
        return -2146435070;
    }

    let tx = gnm_worker_tx();
    unsafe {
        for i in 0..(count as usize) {
            let dcb_ptr = *dcb_gpu_addrs.add(i);
            let dcb_size = *dcb_sizes_in_bytes.add(i);
            if !dcb_ptr.is_null() && dcb_size >= 4 {
                let dwords = std::slice::from_raw_parts(dcb_ptr, (dcb_size as usize) / 4).to_vec();
                let seq = SUBMITTED_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
                let _ = tx.send(GnmWorkItem::SubmitDcb { words: dwords, seq });
            }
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
    let seq = SUBMITTED_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
    let _ = gnm_worker_tx().send(GnmWorkItem::Flip {
        video_out_handle,
        rt_index,
        flip_mode,
        flip_arg,
        seq,
    });
    0
}

extern "C" fn sce_gnm_insert_wait_flip_done(
    _dcb: *mut u32,
    _size_in_dwords: u32,
    _video_out_handle: i32,
    _rt_index: u32,
) -> i32 {
    let target = SUBMITTED_SEQ.load(Ordering::Acquire);
    while COMPLETED_SEQ.load(Ordering::Acquire) < target {
        thread::yield_now();
    }
    0
}

extern "C" fn sce_gnm_flush_garlic() -> i32 {
    let target = SUBMITTED_SEQ.load(Ordering::Acquire);
    let mut spins = 0;
    while COMPLETED_SEQ.load(Ordering::Acquire) < target && spins < 5000 {
        thread::sleep(Duration::from_micros(50));
        spins += 1;
    }
    let _ = video_out::current_flip_count();
    0
}

extern "C" fn sce_gnm_are_submits_allowed() -> i32 {
    1
}

extern "C" fn sce_gnm_draw_init_default_hardware_state(_dcb: *mut u32, _size_in_dwords: u32) -> u32 {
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
        "sceGnmInsertWaitFlipDone",
        sce_gnm_insert_wait_flip_done as *const () as usize,
    );
    handlers.insert(
        "sceGnmAreSubmitsAllowed",
        sce_gnm_are_submits_allowed as *const () as usize,
    );
    handlers.insert("sceGnmFlushGarlic", sce_gnm_flush_garlic as *const () as usize);
    handlers.insert(
        "sceGnmDrawInitDefaultHardwareState350",
        sce_gnm_draw_init_default_hardware_state as *const () as usize,
    );
}
