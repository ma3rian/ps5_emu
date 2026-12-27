use crate::hle::global_registry;
use std::arch::asm;
use std::ffi::CStr;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub const GUEST_DLSYM_STUB_ADDR: usize = 0x0000_0009_2000_0000;

static HOST_FS_BASE: AtomicUsize = AtomicUsize::new(0);
static GUEST_FS_BASE: AtomicUsize = AtomicUsize::new(0);
static SECCOMP_INSTALLED: AtomicBool = AtomicBool::new(false);

const ARCH_SET_FS: usize = 0x1002;
const ARCH_GET_FS: usize = 0x1003;

#[cfg(unix)]
pub unsafe fn set_fs_base(addr: usize) {
    libc::syscall(libc::SYS_arch_prctl, ARCH_SET_FS, addr);
}

#[cfg(unix)]
pub unsafe fn get_fs_base() -> usize {
    let mut base: usize = 0;
    libc::syscall(libc::SYS_arch_prctl, ARCH_GET_FS, &mut base as *mut usize);
    base
}

pub unsafe fn activate_guest_fs(guest_fs: usize) {
    let host_fs = get_fs_base();
    HOST_FS_BASE.store(host_fs, Ordering::SeqCst);
    GUEST_FS_BASE.store(guest_fs, Ordering::SeqCst);
    set_fs_base(guest_fs);
}

pub struct HostFsGuard {
    was_guest: bool,
}

impl HostFsGuard {
    pub fn enter() -> Self {
        let host_fs = HOST_FS_BASE.load(Ordering::Acquire);
        let guest_fs = GUEST_FS_BASE.load(Ordering::Acquire);
        if host_fs == 0 || guest_fs == 0 {
            return Self { was_guest: false };
        }
        let cur_fs = unsafe { get_fs_base() };
        let was_guest = cur_fs == guest_fs;
        if was_guest {
            unsafe {
                set_fs_base(host_fs);
            }
        }
        Self { was_guest }
    }
}

impl Drop for HostFsGuard {
    fn drop(&mut self) {
        if self.was_guest {
            let guest_fs = GUEST_FS_BASE.load(Ordering::Acquire);
            if guest_fs != 0 {
                unsafe {
                    set_fs_base(guest_fs);
                }
            }
        }
    }
}

pub fn translate_ps5_path(guest_path: *const std::os::raw::c_char) -> Option<String> {
    if guest_path.is_null() {
        return None;
    }
    let raw = unsafe { CStr::from_ptr(guest_path).to_str().ok()? };
    if let Some(rest) = raw.strip_prefix("/app0/") {
        Some(format!("./game_data/{}", rest))
    } else if raw == "/app0" {
        Some("./game_data".to_string())
    } else if let Some(rest) = raw.strip_prefix("/savedata0/") {
        Some(format!("./save_data/{}", rest))
    } else {
        Some(raw.to_string())
    }
}

#[cfg(unix)]
extern "C" fn sigsys_handler(_sig: libc::c_int, info: *mut libc::siginfo_t, ucontext: *mut libc::c_void) {
    let _guard = HostFsGuard::enter();
    if info.is_null() || ucontext.is_null() {
        return;
    }

    unsafe {
        let uc = &mut *(ucontext as *mut libc::ucontext_t);
        let gregs = &mut uc.uc_mcontext.gregs;

        let sys_num = gregs[libc::REG_RAX as usize] as i64;
        let arg1 = gregs[libc::REG_RDI as usize] as usize;
        let arg2 = gregs[libc::REG_RSI as usize] as usize;
        let arg3 = gregs[libc::REG_RDX as usize] as usize;

        match sys_num {
            1 => {
                println!("[PS5 Syscall] Guest called SYS_exit({})", arg1);
                libc::_exit(arg1 as i32);
            }
            4 => {
                let written = libc::write(arg1 as i32, arg2 as *const libc::c_void, arg3);
                if written >= 0 {
                    gregs[libc::REG_RAX as usize] = written as i64;
                    gregs[libc::REG_EFL as usize] &= !1;
                } else {
                    gregs[libc::REG_RAX as usize] = libc::EIO as i64;
                    gregs[libc::REG_EFL as usize] |= 1;
                }
            }
            20 => {
                let pid = libc::getpid() as i64;
                gregs[libc::REG_RAX as usize] = pid;
                gregs[libc::REG_EFL as usize] &= !1;
            }
            591 => {
                if arg2 != 0 && arg3 != 0 {
                    if let Ok(sym) = CStr::from_ptr(arg2 as *const libc::c_char).to_str() {
                        let resolved = global_registry().resolve(sym);
                        *(arg3 as *mut usize) = resolved;
                        gregs[libc::REG_RAX as usize] = 0;
                        gregs[libc::REG_EFL as usize] &= !1;
                        return;
                    }
                }
                gregs[libc::REG_RAX as usize] = libc::EINVAL as i64;
                gregs[libc::REG_EFL as usize] |= 1;
            }
            608 => {
                if arg3 != 0 {
                    *(arg3 as *mut usize) = 0;
                }
                gregs[libc::REG_RAX as usize] = 0;
                gregs[libc::REG_EFL as usize] &= !1;
            }
            _ => {
                let _ = arg1;
                gregs[libc::REG_RAX as usize] = 0;
                gregs[libc::REG_EFL as usize] &= !1;
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub unsafe fn set_fs_base(_addr: usize) {}

#[cfg(target_os = "windows")]
pub unsafe fn get_fs_base() -> usize { 0 }

#[cfg(target_os = "windows")]
pub fn install_guest_seccomp() {
    if !SECCOMP_INSTALLED.swap(true, Ordering::SeqCst) {
        unsafe { win_sys::install_windows_veh(); }
        println!("[VEH] Installed Windows Vectored Exception Handler for raw PS5 syscalls");
    }
}

#[cfg(unix)]
pub fn install_guest_seccomp() {
    if SECCOMP_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }

    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = sigsys_handler as *const () as usize;
        sa.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER;
        libc::sigemptyset(&mut sa.sa_mask);
        if libc::sigaction(libc::SIGSYS, &sa, ptr::null_mut()) != 0 {
            panic!("Failed to install SIGSYS handler");
        }

        #[repr(C)]
        struct SockFilter {
            code: u16,
            jt: u8,
            jf: u8,
            k: u32,
        }

        #[repr(C)]
        struct SockFprog {
            len: u16,
            filter: *const SockFilter,
        }

        let filter = [
            SockFilter { code: 0x20, jt: 0, jf: 0, k: 12 },
            SockFilter { code: 0x35, jt: 0, jf: 2, k: 0x0000_0008 },
            SockFilter { code: 0x35, jt: 1, jf: 0, k: 0x0000_0100 },
            SockFilter { code: 0x06, jt: 0, jf: 0, k: 0x0003_0000 },
            SockFilter { code: 0x06, jt: 0, jf: 0, k: 0x7fff_0000 },
        ];

        let prog = SockFprog {
            len: filter.len() as u16,
            filter: filter.as_ptr(),
        };

        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
        if libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog as *const SockFprog) != 0 {
            panic!("Failed to install seccomp-bpf filter: {}", std::io::Error::last_os_error());
        }
        let _ = asm!("nop");
    }
}

#[cfg(target_os = "windows")]
mod win_sys {
    use super::*;
    use std::os::raw::c_char;

    #[repr(C)]
    struct ExceptionRecord {
        exception_code: u32,
        exception_flags: u32,
        exception_record: *mut ExceptionRecord,
        exception_address: *mut std::ffi::c_void,
        number_parameters: u32,
        exception_information: [usize; 15],
    }

    #[repr(C)]
    struct Context64 {
        p1_home: u64, p2_home: u64, p3_home: u64, p4_home: u64, p5_home: u64, p6_home: u64,
        context_flags: u32, mx_csr: u32,
        seg_cs: u16, seg_ds: u16, seg_es: u16, seg_fs: u16, seg_gs: u16, seg_ss: u16,
        eflags: u32,
        dr0: u64, dr1: u64, dr2: u64, dr3: u64, dr6: u64, dr7: u64,
        rax: u64, rcx: u64, rdx: u64, rbx: u64, rsp: u64, rbp: u64, rsi: u64, rdi: u64,
        r8: u64, r9: u64, r10: u64, r11: u64, r12: u64, r13: u64, r14: u64, r15: u64,
        rip: u64,
    }

    #[repr(C)]
    struct ExceptionPointers {
        exception_record: *mut ExceptionRecord,
        context_record: *mut Context64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn AddVectoredExceptionHandler(first: u32, handler: unsafe extern "system" fn(*mut ExceptionPointers) -> i32) -> *mut std::ffi::c_void;
    }

    unsafe extern "system" fn veh_syscall_handler(ep: *mut ExceptionPointers) -> i32 {
        let rec = &*(*ep).exception_record;
        if rec.exception_code != 0xC000_0096 {
            return 0;
        }
        let ctx = &mut *(*ep).context_record;
        let ip = ctx.rip as *const u8;
        if *ip == 0x0F && *ip.add(1) == 0x05 {
            ctx.rip += 2;
            let sys_num = ctx.rax as i64;
            let arg1 = ctx.rdi as usize;
            let arg2 = ctx.rsi as usize;
            let arg3 = ctx.rdx as usize;
            match sys_num {
                1 => std::process::exit(arg1 as i32),
                4 => {
                    if arg1 == 1 || arg1 == 2 {
                        let slice = std::slice::from_raw_parts(arg2 as *const u8, arg3);
                        let _ = std::io::Write::write_all(&mut std::io::stdout(), slice);
                    }
                    ctx.rax = arg3 as u64;
                    ctx.eflags &= !1;
                }
                20 => {
                    ctx.rax = crate::win32_shim::GetCurrentProcessId() as u64;
                    ctx.eflags &= !1;
                }
                591 => {
                    if arg2 != 0 && arg3 != 0 {
                        if let Ok(sym) = CStr::from_ptr(arg2 as *const c_char).to_str() {
                            let addr = global_registry().resolve(sym);
                            *(arg3 as *mut usize) = addr;
                            ctx.rax = 0;
                            ctx.eflags &= !1;
                            return -1;
                        }
                    }
                    ctx.rax = 22;
                    ctx.eflags |= 1;
                }
                _ => {
                    ctx.rax = 0;
                    ctx.eflags &= !1;
                }
            }
            return -1;
        }
        0
    }

    pub unsafe fn install_windows_veh() {
        AddVectoredExceptionHandler(1, veh_syscall_handler);
    }
}
