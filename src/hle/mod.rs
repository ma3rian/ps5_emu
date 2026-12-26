pub mod audio_out;
pub mod fios2;
pub mod gnm_driver;
pub mod libc_internal;
pub mod libkernel;
pub mod net;
pub mod pad;
pub mod save_data;
pub mod system_service;
pub mod video_out;

use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::ffi::CStr;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

static GLOBAL_REGISTRY: OnceLock<NidRegistry> = OnceLock::new();
static RESOLVED_NID_COUNT: AtomicUsize = AtomicUsize::new(0);
static STUBBED_NID_COUNT: AtomicUsize = AtomicUsize::new(0);
static TOTAL_NID_DB_COUNT: AtomicUsize = AtomicUsize::new(0);

pub fn nid_stats() -> (usize, usize, usize) {
    (
        RESOLVED_NID_COUNT.load(Ordering::Relaxed),
        STUBBED_NID_COUNT.load(Ordering::Relaxed),
        TOTAL_NID_DB_COUNT.load(Ordering::Relaxed),
    )
}

pub fn global_registry() -> &'static NidRegistry {
    GLOBAL_REGISTRY.get_or_init(NidRegistry::new)
}

#[repr(C, align(16))]
struct CrtGlobals {
    is_threaded: i32,
    environ: usize,
    progname_ptr: usize,
    progname_buf: [u8; 16],
}

static mut CRT_GLOBALS: CrtGlobals = CrtGlobals {
    is_threaded: 1,
    environ: 0,
    progname_ptr: 0,
    progname_buf: *b"ps5_app\0\0\0\0\0\0\0\0\0",
};

extern "C" fn stub_sce_ok() -> i32 {
    0
}

extern "C" fn hle_getargc() -> i32 {
    1
}

extern "C" fn hle_getargv() -> *const *const std::os::raw::c_char {
    static mut ARGV: (usize, usize) = (0, 0);
    unsafe {
        ARGV.0 = &raw const CRT_GLOBALS.progname_buf as usize;
        &raw const ARGV.0 as *const *const std::os::raw::c_char
    }
}

extern "C" fn hle_puts(s: *const std::os::raw::c_char) -> i32 {
    let _guard = HostFsGuard::enter();
    if !s.is_null() {
        unsafe {
            if let Ok(text) = CStr::from_ptr(s).to_str() {
                println!("{}", text);
            }
        }
    }
    0
}

extern "C" fn hle_printf(fmt: *const std::os::raw::c_char, a1: usize, a2: usize, a3: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    if !fmt.is_null() {
        unsafe {
            if let Ok(text) = CStr::from_ptr(fmt).to_str() {
                let rendered = text
                    .replacen("%s", &{
                        if a1 > 0x1000 {
                            CStr::from_ptr(a1 as *const std::os::raw::c_char).to_string_lossy().into_owned()
                        } else {
                            "(null)".to_string()
                        }
                    }, 1)
                    .replacen("%d", &(a1 as i32).to_string(), 1)
                    .replacen("%x", &format!("{:x}", a1), 1)
                    .replacen("%p", &format!("{:#x}", a1), 1);
                let _ = (a2, a3);
                print!("{}", rendered);
            }
        }
    }
    0
}

extern "C" fn hle_exit(code: i32) -> ! {
    let _guard = HostFsGuard::enter();
    println!("\n[PS5 CRT] exit({}) called by payload.", code);
    unsafe { std::process::exit(code) }
}

extern "C" fn sce_kernel_debug_out_text(_channel: i32, text: *const std::os::raw::c_char) -> i32 {
    let _guard = HostFsGuard::enter();
    if !text.is_null() {
        unsafe {
            if let Ok(s) = CStr::from_ptr(text).to_str() {
                print!("[PS5 DebugOut] {}", s);
            }
        }
    }
    0
}

extern "C" fn sce_kernel_usleep(microseconds: u32) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe {
        std::thread::sleep(std::time::Duration::from_micros(microseconds as u64));
    }
    0
}

extern "C" fn sce_kernel_get_process_time(out_time: *mut u64) -> i32 {
    let _guard = HostFsGuard::enter();
    if !out_time.is_null() {
        unsafe {
            let mut ts: libc::timespec = std::mem::zeroed();
            libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
            *out_time = (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1_000;
        }
    }
    0
}

extern "C" fn sce_user_service_get_initial_user(user_id: *mut i32) -> i32 {
    if !user_id.is_null() {
        unsafe {
            *user_id = 1;
        }
    }
    0
}

pub struct NidRegistry {
    nid_to_name: HashMap<String, String>,
    name_to_fn: HashMap<&'static str, usize>,
}

impl NidRegistry {
    pub fn new() -> Self {
        unsafe {
            CRT_GLOBALS.progname_ptr = &raw const CRT_GLOBALS.progname_buf as usize;
        }

        let mut nid_to_name: HashMap<String, String> = HashMap::new();
        if let Ok(json_text) = fs::read_to_string("./nids.json") {
            if let Ok(parsed) = serde_json::from_str::<HashMap<String, String>>(&json_text) {
                println!("[NID DB] Loaded {} symbol entries from ./nids.json", parsed.len());
                TOTAL_NID_DB_COUNT.store(parsed.len(), Ordering::Relaxed);
                nid_to_name = parsed;
            }
        }

        let mut name_to_fn: HashMap<&'static str, usize> = HashMap::new();
        unsafe {
            name_to_fn.insert("__isthreaded", &raw const CRT_GLOBALS.is_threaded as usize);
            name_to_fn.insert("environ", &raw const CRT_GLOBALS.environ as usize);
            name_to_fn.insert("__progname", &raw const CRT_GLOBALS.progname_ptr as usize);
        }
        name_to_fn.insert("getargc", hle_getargc as *const () as usize);
        name_to_fn.insert("getargv", hle_getargv as *const () as usize);
        name_to_fn.insert("puts", hle_puts as *const () as usize);
        name_to_fn.insert("printf", hle_printf as *const () as usize);
        name_to_fn.insert("exit", hle_exit as *const () as usize);
        name_to_fn.insert("sceKernelDlsym", crate::syscall::GUEST_DLSYM_STUB_ADDR);
        name_to_fn.insert("getpid", crate::syscall::GUEST_DLSYM_STUB_ADDR);

        name_to_fn.insert("sceKernelDebugOutText", sce_kernel_debug_out_text as *const () as usize);
        name_to_fn.insert("sceKernelUsleep", sce_kernel_usleep as *const () as usize);
        name_to_fn.insert("sceKernelGetProcessTime", sce_kernel_get_process_time as *const () as usize);
        name_to_fn.insert("sceSysmoduleLoadModule", stub_sce_ok as *const () as usize);
        name_to_fn.insert("sceUserServiceInitialize", stub_sce_ok as *const () as usize);
        name_to_fn.insert("sceUserServiceGetInitialUser", sce_user_service_get_initial_user as *const () as usize);

        libc_internal::register_by_name(&mut name_to_fn);
        fios2::register_by_name(&mut name_to_fn);
        libkernel::register_by_name(&mut name_to_fn);
        video_out::register_by_name(&mut name_to_fn);
        audio_out::register_by_name(&mut name_to_fn);
        pad::register_by_name(&mut name_to_fn);
        gnm_driver::register_by_name(&mut name_to_fn);
        system_service::register_by_name(&mut name_to_fn);
        net::register_by_name(&mut name_to_fn);
        save_data::register_by_name(&mut name_to_fn);

        Self { nid_to_name, name_to_fn }
    }

    pub fn resolve(&self, full_symbol: &str) -> usize {
        let nid = full_symbol.split('#').next().unwrap_or(full_symbol);
        let func_name = self.nid_to_name.get(nid).map(|s| s.as_str()).unwrap_or(nid);

        if let Some(&addr) = self.name_to_fn.get(func_name) {
            RESOLVED_NID_COUNT.fetch_add(1, Ordering::Relaxed);
            println!("  [NID] Resolved {} ({}) -> HLE ({:#x})", nid, func_name, addr);
            addr
        } else {
            STUBBED_NID_COUNT.fetch_add(1, Ordering::Relaxed);
            let stub_addr = stub_sce_ok as *const () as usize;
            println!("  [NID] Stubbed  {} ({}) -> SCE_OK ({:#x})", nid, func_name, stub_addr);
            stub_addr
        }
    }
}
