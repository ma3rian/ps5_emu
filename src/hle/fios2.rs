use crate::syscall::{translate_ps5_path, HostFsGuard};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

static NEXT_FH: AtomicI32 = AtomicI32::new(100);
static FIOS_HANDLES: OnceLock<Mutex<HashMap<i32, File>>> = OnceLock::new();

fn handles() -> &'static Mutex<HashMap<i32, File>> {
    FIOS_HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}

extern "C" fn sce_fios_initialize(_params: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    println!("[libSceFios2] sceFiosInitialize() -> SCE_OK");
    0
}

extern "C" fn sce_fios_terminate() -> i32 {
    0
}

extern "C" fn sce_fios_file_exists_sync(_attr: usize, path: *const libc::c_char) -> bool {
    let _guard = HostFsGuard::enter();
    let Some(host_path) = translate_ps5_path(path) else {
        return false;
    };
    Path::new(&host_path).exists()
}

extern "C" fn sce_fios_file_get_size_sync(_attr: usize, path: *const libc::c_char) -> i64 {
    let _guard = HostFsGuard::enter();
    let Some(host_path) = translate_ps5_path(path) else {
        return -1;
    };
    std::fs::metadata(&host_path).map(|m| m.len() as i64).unwrap_or(-1)
}

extern "C" fn sce_fios_fh_open_sync(
    _attr: usize,
    fh_out: *mut i32,
    path: *const libc::c_char,
    open_params: *const i32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let Some(host_path) = translate_ps5_path(path) else {
        return -2140143614; // SCE_FIOS_ERROR_BAD_PATH
    };

    let flags = if open_params.is_null() { 1 } else { unsafe { *open_params } };
    let write_mode = (flags & 0x2) != 0;
    let create_mode = (flags & 0x4) != 0;

    let file_res = OpenOptions::new()
        .read(true)
        .write(write_mode)
        .create(create_mode)
        .open(&host_path);

    match file_res {
        Ok(file) => {
            let fh = NEXT_FH.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut map) = handles().lock() {
                map.insert(fh, file);
            }
            if !fh_out.is_null() {
                unsafe {
                    *fh_out = fh;
                }
            }
            println!("[libSceFios2] Opened '{}' -> FH {}", host_path, fh);
            0
        }
        Err(_) => -2140143613, // SCE_FIOS_ERROR_CANT_OPEN
    }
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
    if let Ok(mut map) = handles().lock() {
        if let Some(file) = map.get_mut(&fh) {
            let slice = unsafe { std::slice::from_raw_parts_mut(buf, length as usize) };
            return file.read(slice).map(|n| n as i64).unwrap_or(-1);
        }
    }
    -1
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
    if let Ok(mut map) = handles().lock() {
        if let Some(file) = map.get_mut(&fh) {
            let slice = unsafe { std::slice::from_raw_parts(buf, length as usize) };
            return file.write(slice).map(|n| n as i64).unwrap_or(-1);
        }
    }
    -1
}

extern "C" fn sce_fios_fh_seek(fh: i32, offset: i64, whence: i32) -> i64 {
    let _guard = HostFsGuard::enter();
    let seek_pos = match whence {
        0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        2 => SeekFrom::End(offset),
        _ => return -1,
    };
    if let Ok(mut map) = handles().lock() {
        if let Some(file) = map.get_mut(&fh) {
            return file.seek(seek_pos).map(|pos| pos as i64).unwrap_or(-1);
        }
    }
    -1
}

extern "C" fn sce_fios_fh_get_size(fh: i32) -> i64 {
    let _guard = HostFsGuard::enter();
    if let Ok(map) = handles().lock() {
        if let Some(file) = map.get(&fh) {
            return file.metadata().map(|m| m.len() as i64).unwrap_or(-1);
        }
    }
    -1
}

extern "C" fn sce_fios_fh_close_sync(_attr: usize, fh: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    if let Ok(mut map) = handles().lock() {
        map.remove(&fh);
    }
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceFiosInitialize", sce_fios_initialize as *const () as usize);
    handlers.insert("sceFiosTerminate", sce_fios_terminate as *const () as usize);
    handlers.insert("sceFiosFileExistsSync", sce_fios_file_exists_sync as *const () as usize);
    handlers.insert("sceFiosFileGetSizeSync", sce_fios_file_get_size_sync as *const () as usize);
    handlers.insert("sceFiosFHOpenSync", sce_fios_fh_open_sync as *const () as usize);
    handlers.insert("sceFiosFHReadSync", sce_fios_fh_read_sync as *const () as usize);
    handlers.insert("sceFiosFHWriteSync", sce_fios_fh_write_sync as *const () as usize);
    handlers.insert("sceFiosFHSeek", sce_fios_fh_seek as *const () as usize);
    handlers.insert("sceFiosFHGetSize", sce_fios_fh_get_size as *const () as usize);
    handlers.insert("sceFiosFHCloseSync", sce_fios_fh_close_sync as *const () as usize);
}
