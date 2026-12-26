use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::fs;
use std::ptr;

extern "C" fn sce_system_service_hide_splash_screen() -> i32 {
    let _guard = HostFsGuard::enter();
    println!("[libSceSystemService] Splash screen hidden -> game active");
    0
}

extern "C" fn sce_system_service_get_status(status_ptr: *mut u32) -> i32 {
    if !status_ptr.is_null() {
        unsafe {
            *status_ptr = 0;
        }
    }
    0
}

extern "C" fn sce_save_data_initialize(_param: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    let _ = fs::create_dir_all("./save_data");
    println!("[libSceSaveData] Initialized save directory ./save_data");
    0
}

extern "C" fn sce_save_data_mount(_mount: usize, mount_result: *mut [u8; 32]) -> i32 {
    let _guard = HostFsGuard::enter();
    if !mount_result.is_null() {
        unsafe {
            let path = b"/savedata0\0";
            ptr::copy_nonoverlapping(path.as_ptr(), mount_result as *mut u8, path.len());
        }
    }
    0
}

extern "C" fn sce_save_data_umount(_mount_point: usize) -> i32 {
    0
}

extern "C" fn sce_np_get_state(_user_id: i32, state_out: *mut i32) -> i32 {
    if !state_out.is_null() {
        unsafe {
            *state_out = 1;
        }
    }
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceSystemServiceHideSplashScreen", sce_system_service_hide_splash_screen as *const () as usize);
    handlers.insert("sceSystemServiceGetStatus", sce_system_service_get_status as *const () as usize);
    handlers.insert("sceSaveDataInitialize", sce_save_data_initialize as *const () as usize);
    handlers.insert("sceSaveDataInitialize3", sce_save_data_initialize as *const () as usize);
    handlers.insert("sceSaveDataMount", sce_save_data_mount as *const () as usize);
    handlers.insert("sceSaveDataMount2", sce_save_data_mount as *const () as usize);
    handlers.insert("sceSaveDataUmount", sce_save_data_umount as *const () as usize);
    handlers.insert("sceNpGetState", sce_np_get_state as *const () as usize);
}
