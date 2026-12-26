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

pub unsafe fn set_fs_base(addr: usize) {
    libc::syscall(libc::SYS_arch_prctl, ARCH_SET_FS, addr);
}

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

pub fn translate_ps5_path(guest_path: *const libc::c_char) -> Option<String> {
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
