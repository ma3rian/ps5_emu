use crate::gpu::hud;
use crate::syscall::{translate_ps5_path, HostFsGuard};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

struct FiosFileEntry {
    file: File,
    is_save: bool,
}

static FIOS_HANDLES: OnceLock<Mutex<HashMap<i32, FiosFileEntry>>> = OnceLock::new();
static NEXT_FH: AtomicI32 = AtomicI32::new(100);

fn fios_handles() -> &'static Mutex<HashMap<i32, FiosFileEntry>> {
    FIOS_HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}

extern "C" fn sce_fios_initialize(_params: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    println!("[libSceFios2] sceFiosInitialize() -> OK");
    0
}

extern "C" fn sce_fios_terminate() {}

extern "C" fn sce_fios_fh_open_sync(
    _attr: usize,
    fh_out: *mut i32,
    path: *const std::os::raw::c_char,
    open_params: *const u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let Some(host_path) = translate_ps5_path(path) else {
        return -2146172926;
    };

    let is_save = host_path.starts_with("./save_data");
    if is_save {
        hud::notify_save_activity("SAVE DATA: OPENING...");
    }

    let flags = if open_params.is_null() {
        1
    } else {
        unsafe { *open_params }
    };

    let mut opts = OpenOptions::new();
    if (flags & 0x2) != 0 {
        opts.write(true).create(true);
        if (flags & 0x1) != 0 {
            opts.read(true);
        }
    } else {
        opts.read(true);
    }

    let Ok(file) = opts.open(&host_path) else {
        return -2146172924;
    };

    let fh = NEXT_FH.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut map) = fios_handles().lock() {
        map.insert(fh, FiosFileEntry { file, is_save });
    }
    if !fh_out.is_null() {
        unsafe {
            *fh_out = fh;
        }
    }
    println!("[libSceFios2] sceFiosFHOpenSync('{}') -> fh {}", host_path, fh);
    0
}

extern "C" fn sce_fios_fh_read_sync(
    _attr: usize,
    fh: i32,
    buf: *mut u8,
    length: i64,
) -> i64 {
    let _guard = HostFsGuard::enter();
    if buf.is_null() || length <= 0 {
        return 0;
    }
    if let Ok(mut map) = fios_handles().lock() {
        if let Some(entry) = map.get_mut(&fh) {
            if entry.is_save {
                hud::notify_save_activity("SAVE DATA: LOADING...");
            }
            let slice = unsafe { std::slice::from_raw_parts_mut(buf, length as usize) };
            if let Ok(n) = entry.file.read(slice) {
                return n as i64;
            }
        }
    }
    -2146172924
}

extern "C" fn sce_fios_fh_write_sync(
    _attr: usize,
    fh: i32,
    buf: *const u8,
    length: i64,
) -> i64 {
    let _guard = HostFsGuard::enter();
    if buf.is_null() || length <= 0 {
        return 0;
    }
    if let Ok(mut map) = fios_handles().lock() {
        if let Some(entry) = map.get_mut(&fh) {
            if entry.is_save {
                hud::notify_save_activity("SAVE DATA: SAVING...");
            }
            let slice = unsafe { std::slice::from_raw_parts(buf, length as usize) };
            if let Ok(n) = entry.file.write(slice) {
                return n as i64;
            }
        }
    }
    -2146172924
}

extern "C" fn sce_fios_fh_seek(fh: i32, offset: i64, whence: i32) -> i64 {
    let _guard = HostFsGuard::enter();
    let pos = match whence {
        0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        2 => SeekFrom::End(offset),
        _ => return -2146172926,
    };
    if let Ok(mut map) = fios_handles().lock() {
        if let Some(entry) = map.get_mut(&fh) {
            if let Ok(new_pos) = entry.file.seek(pos) {
                return new_pos as i64;
            }
        }
    }
    -2146172924
}

extern "C" fn sce_fios_fh_close_sync(_attr: usize, fh: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    if let Ok(mut map) = fios_handles().lock() {
        map.remove(&fh);
    }
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceFiosInitialize", sce_fios_initialize as *const () as usize);
    handlers.insert("sceFiosTerminate", sce_fios_terminate as *const () as usize);
    handlers.insert("sceFiosFHOpenSync", sce_fios_fh_open_sync as *const () as usize);
    handlers.insert("sceFiosFHReadSync", sce_fios_fh_read_sync as *const () as usize);
    handlers.insert("sceFiosFHWriteSync", sce_fios_fh_write_sync as *const () as usize);
    handlers.insert("sceFiosFHSeek", sce_fios_fh_seek as *const () as usize);
    handlers.insert("sceFiosFHCloseSync", sce_fios_fh_close_sync as *const () as usize);
}
