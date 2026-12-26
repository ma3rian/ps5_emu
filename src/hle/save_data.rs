use crate::gpu::hud;
use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::ffi::CStr;
use std::fs;
use std::sync::atomic::{AtomicI32, Ordering};

#[repr(C)]
pub struct SceSaveDataMount {
    pub user_id: i32,
    pub pad: i32,
    pub title_id: *const std::os::raw::c_char,
    pub dir_name: *const std::os::raw::c_char,
    pub fingerprint: *const std::os::raw::c_char,
    pub blocks: u64,
    pub mount_mode: u32,
}

#[repr(C)]
pub struct SceSaveDataMountResult {
    pub mount_point: [u8; 16],
    pub required_blocks: u64,
    pub mount_status: u32,
}

static DIALOG_STATUS: AtomicI32 = AtomicI32::new(0);

extern "C" fn sce_save_data_initialize(_init: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    let _ = fs::create_dir_all("./save_data");
    println!("[libSceSaveData] sceSaveDataInitialize() -> OK");
    0
}

extern "C" fn sce_save_data_terminate() -> i32 {
    0
}

extern "C" fn sce_save_data_mount(
    mount: *const SceSaveDataMount,
    result: *mut SceSaveDataMountResult,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let dir_str = if !mount.is_null() {
        unsafe {
            let dptr = (*mount).dir_name;
            if !dptr.is_null() {
                CStr::from_ptr(dptr).to_string_lossy().into_owned()
            } else {
                "default".to_string()
            }
        }
    } else {
        "default".to_string()
    };

    let host_dir = format!("./save_data/{}", dir_str);
    let _ = fs::create_dir_all(&host_dir);
    hud::notify_save_activity(&format!("MOUNTED /SAVEDATA0 ({})", dir_str));
    println!("[libSceSaveData] Mounted '{}' -> /savedata0", host_dir);

    if !result.is_null() {
        unsafe {
            (*result).mount_point = [0u8; 16];
            let mp = b"/savedata0\0";
            (&mut (*result).mount_point)[..mp.len()].copy_from_slice(mp);
            (*result).required_blocks = 0;
            (*result).mount_status = 0;
        }
    }
    0
}

extern "C" fn sce_save_data_umount(_mount_point: *const std::os::raw::c_char) -> i32 {
    let _guard = HostFsGuard::enter();
    hud::notify_save_activity("SAVEDATA COMMITTED");
    println!("[libSceSaveData] sceSaveDataUmount() -> OK");
    0
}

extern "C" fn sce_save_data_delete(del_param: *const SceSaveDataMount) -> i32 {
    let _guard = HostFsGuard::enter();
    if !del_param.is_null() {
        unsafe {
            let dptr = (*del_param).dir_name;
            if !dptr.is_null() {
                let name = CStr::from_ptr(dptr).to_string_lossy();
                let _ = fs::remove_dir_all(format!("./save_data/{}", name));
            }
        }
    }
    0
}

extern "C" fn sce_save_data_dialog_initialize() -> i32 {
    DIALOG_STATUS.store(1, Ordering::SeqCst);
    0
}

extern "C" fn sce_save_data_dialog_open(_param: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    hud::notify_save_activity("SAVEDATA DIALOG: OK");
    DIALOG_STATUS.store(3, Ordering::SeqCst);
    0
}

extern "C" fn sce_save_data_dialog_update_status() -> i32 {
    DIALOG_STATUS.load(Ordering::SeqCst)
}

extern "C" fn sce_save_data_dialog_get_result(res_out: *mut i32) -> i32 {
    if !res_out.is_null() {
        unsafe {
            // 0 = SCE_COMMON_DIALOG_RESULT_OK
            *res_out = 0;
        }
    }
    0
}

extern "C" fn sce_save_data_dialog_terminate() -> i32 {
    DIALOG_STATUS.store(0, Ordering::SeqCst);
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceSaveDataInitialize", sce_save_data_initialize as *const () as usize);
    handlers.insert("sceSaveDataInitialize3", sce_save_data_initialize as *const () as usize);
    handlers.insert("sceSaveDataTerminate", sce_save_data_terminate as *const () as usize);
    handlers.insert("sceSaveDataMount", sce_save_data_mount as *const () as usize);
    handlers.insert("sceSaveDataMount2", sce_save_data_mount as *const () as usize);
    handlers.insert("sceSaveDataUmount", sce_save_data_umount as *const () as usize);
    handlers.insert("sceSaveDataDelete", sce_save_data_delete as *const () as usize);
    handlers.insert("sceSaveDataDialogInitialize", sce_save_data_dialog_initialize as *const () as usize);
    handlers.insert("sceSaveDataDialogOpen", sce_save_data_dialog_open as *const () as usize);
    handlers.insert("sceSaveDataDialogUpdateStatus", sce_save_data_dialog_update_status as *const () as usize);
    handlers.insert("sceSaveDataDialogGetResult", sce_save_data_dialog_get_result as *const () as usize);
    handlers.insert("sceSaveDataDialogTerminate", sce_save_data_dialog_terminate as *const () as usize);
}
