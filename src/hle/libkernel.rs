use crate::syscall::{activate_guest_fs, translate_ps5_path, HostFsGuard};
use std::collections::HashMap;
use std::ffi::CString;
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const DIRECT_MEM_BASE: usize = 0x0000_0020_0000_0000;
const WORKER_TLS_BASE: usize = 0x0000_0009_3000_0000;
const WORKER_TLS_STRIDE: usize = 0x1_0000;

static NEXT_DMEM_OFFSET: AtomicUsize = AtomicUsize::new(0);
static NEXT_WORKER_TLS_IDX: AtomicUsize = AtomicUsize::new(0);
static NEXT_SYNC_ID: AtomicI32 = AtomicI32::new(1);

struct EventFlag {
    bits: u64,
}

struct Sema {
    count: i32,
    max_count: i32,
}

static EVENT_FLAGS: OnceLock<Mutex<HashMap<i32, (Mutex<EventFlag>, Condvar)>>> = OnceLock::new();
static SEMAPHORES: OnceLock<Mutex<HashMap<i32, (Mutex<Sema>, Condvar)>>> = OnceLock::new();

fn event_flags() -> &'static Mutex<HashMap<i32, (Mutex<EventFlag>, Condvar)>> {
    EVENT_FLAGS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn semaphores() -> &'static Mutex<HashMap<i32, (Mutex<Sema>, Condvar)>> {
    SEMAPHORES.get_or_init(|| Mutex::new(HashMap::new()))
}

extern "C" fn sce_kernel_allocate_direct_memory(
    _search_start: i64,
    _search_end: i64,
    len: usize,
    alignment: usize,
    _memory_type: i32,
    phys_addr_out: *mut i64,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let align = alignment.max(0x4000);
    let cur = NEXT_DMEM_OFFSET.load(Ordering::SeqCst);
    let aligned = (cur + align - 1) & !(align - 1);
    NEXT_DMEM_OFFSET.store(aligned + len, Ordering::SeqCst);

    if !phys_addr_out.is_null() {
        unsafe {
            *phys_addr_out = aligned as i64;
        }
    }
    0
}

#[cfg(unix)]
mod unix_lk {
    use super::*;
pub extern "C" fn sce_kernel_map_direct_memory(
    addr: *mut *mut std::ffi::c_void,
    len: usize,
    prot: i32,
    _flags: i32,
    direct_memory_start: i64,
    _alignment: usize,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let target = if !addr.is_null() && unsafe { !(*addr).is_null() } {
        unsafe { *addr }
    } else {
        (DIRECT_MEM_BASE + direct_memory_start as usize) as *mut std::ffi::c_void
    };

    let mut host_prot = libc::PROT_READ | libc::PROT_WRITE;
    if prot & 0x4 != 0 {
        host_prot |= libc::PROT_EXEC;
    }

    unsafe {
        let mapped = libc::mmap(
            target,
            len,
            host_prot,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if mapped == libc::MAP_FAILED {
            return -2147352564;
        }
        if !addr.is_null() {
            *addr = mapped;
        }
    }
    0
}

pub extern "C" fn sce_kernel_open(path: *const std::os::raw::c_char, flags: i32, mode: u32) -> i32 {
    let _guard = HostFsGuard::enter();
    let Some(host_path) = translate_ps5_path(path) else {
        return -2147352574;
    };
    let Ok(c_path) = CString::new(host_path) else {
        return -2147352574;
    };

    let mut host_flags = 0;
    let acc = flags & 0x3;
    if acc == 0 {
        host_flags |= libc::O_RDONLY;
    } else if acc == 1 {
        host_flags |= libc::O_WRONLY;
    } else if acc == 2 {
        host_flags |= libc::O_RDWR;
    }
    if flags & 0x0200 != 0 {
        host_flags |= libc::O_CREAT;
    }
    if flags & 0x0400 != 0 {
        host_flags |= libc::O_TRUNC;
    }

    let fd = unsafe { libc::open(c_path.as_ptr(), host_flags, mode) };
    if fd < 0 {
        -2147352574
    } else {
        fd
    }
}

pub extern "C" fn sce_kernel_read(fd: i32, buf: *mut std::ffi::c_void, nbytes: usize) -> isize {
    let _guard = HostFsGuard::enter();
    unsafe { libc::read(fd, buf, nbytes) }
}

pub extern "C" fn sce_kernel_write(fd: i32, buf: *const std::ffi::c_void, nbytes: usize) -> isize {
    let _guard = HostFsGuard::enter();
    unsafe { libc::write(fd, buf, nbytes) }
}

pub extern "C" fn sce_kernel_lseek(fd: i32, offset: i64, whence: i32) -> i64 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::lseek(fd, offset, whence) }
}

pub extern "C" fn sce_kernel_close(fd: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::close(fd) }
}
pub extern "C" fn sce_kernel_create_event_flag(
    ef_out: *mut i32,
    _name: *const std::os::raw::c_char,
    _attr: u32,
    init_pattern: u64,
    _param: usize,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let id = NEXT_SYNC_ID.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut map) = event_flags().lock() {
        map.insert(id, (Mutex::new(EventFlag { bits: init_pattern }), Condvar::new()));
    }
    if !ef_out.is_null() {
        unsafe {
            *ef_out = id;
        }
    }
    0
}

pub extern "C" fn sce_kernel_set_event_flag(ef: i32, bit_pattern: u64) -> i32 {
    let _guard = HostFsGuard::enter();
    if let Ok(map) = event_flags().lock() {
        if let Some((lock, cvar)) = map.get(&ef) {
            if let Ok(mut state) = lock.lock() {
                state.bits |= bit_pattern;
                cvar.notify_all();
                return 0;
            }
        }
    }
    -2147352574
}

pub extern "C" fn sce_kernel_poll_event_flag(
    ef: i32,
    bit_pattern: u64,
    wait_mode: u32,
    result_pat: *mut u64,
) -> i32 {
    let _guard = HostFsGuard::enter();
    if let Ok(map) = event_flags().lock() {
        if let Some((lock, _)) = map.get(&ef) {
            if let Ok(mut state) = lock.lock() {
                let matched = if (wait_mode & 0x1) != 0 {
                    (state.bits & bit_pattern) != 0
                } else {
                    (state.bits & bit_pattern) == bit_pattern
                };
                if matched {
                    if !result_pat.is_null() {
                        unsafe {
                            *result_pat = state.bits;
                        }
                    }
                    if (wait_mode & 0x10) != 0 {
                        state.bits = 0;
                    } else if (wait_mode & 0x20) != 0 {
                        state.bits &= !bit_pattern;
                    }
                    return 0;
                }
                return -2147352541;
            }
        }
    }
    -2147352574
}

pub extern "C" fn sce_kernel_wait_event_flag(
    ef: i32,
    bit_pattern: u64,
    wait_mode: u32,
    result_pat: *mut u64,
    timeout_us: *mut u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let deadline = if timeout_us.is_null() {
        None
    } else {
        Some(Instant::now() + Duration::from_micros(unsafe { *timeout_us } as u64))
    };

    loop {
        if sce_kernel_poll_event_flag(ef, bit_pattern, wait_mode, result_pat) == 0 {
            return 0;
        }
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                return -2147352540;
            }
        }
        std::thread::sleep(Duration::from_micros(250));
    }
}

pub extern "C" fn sce_kernel_create_sema(
    sema_out: *mut i32,
    _name: *const std::os::raw::c_char,
    _attr: u32,
    init_count: i32,
    max_count: i32,
    _param: usize,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let id = NEXT_SYNC_ID.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut map) = semaphores().lock() {
        map.insert(
            id,
            (
                Mutex::new(Sema {
                    count: init_count,
                    max_count: max_count.max(1),
                }),
                Condvar::new(),
            ),
        );
    }
    if !sema_out.is_null() {
        unsafe {
            *sema_out = id;
        }
    }
    0
}

pub extern "C" fn sce_kernel_signal_sema(sema: i32, signal_count: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    if let Ok(map) = semaphores().lock() {
        if let Some((lock, cvar)) = map.get(&sema) {
            if let Ok(mut state) = lock.lock() {
                state.count = (state.count + signal_count).min(state.max_count);
                cvar.notify_all();
                return 0;
            }
        }
    }
    -2147352574
}

pub extern "C" fn sce_kernel_wait_sema(sema: i32, need_count: i32, timeout_us: *mut u32) -> i32 {
    let _guard = HostFsGuard::enter();
    let deadline = if timeout_us.is_null() {
        None
    } else {
        Some(Instant::now() + Duration::from_micros(unsafe { *timeout_us } as u64))
    };

    loop {
        if let Ok(map) = semaphores().lock() {
            if let Some((lock, _)) = map.get(&sema) {
                if let Ok(mut state) = lock.lock() {
                    if state.count >= need_count {
                        state.count -= need_count;
                        return 0;
                    }
                }
            }
        }
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                return -2147352540;
            }
        }
        std::thread::sleep(Duration::from_micros(250));
    }
}
#[repr(C)]
struct GuestThreadBootstrap {
    start_routine: extern "C" fn(*mut std::ffi::c_void) -> *mut std::ffi::c_void,
    arg: *mut std::ffi::c_void,
    guest_tls_base: usize,
}

pub extern "C" fn guest_pthread_trampoline(ctx_ptr: *mut std::ffi::c_void) -> *mut std::ffi::c_void {
    unsafe {
        let ctx = Box::from_raw(ctx_ptr as *mut GuestThreadBootstrap);
        activate_guest_fs(ctx.guest_tls_base);
        (ctx.start_routine)(ctx.arg)
    }
}

pub extern "C" fn sce_pthread_create(
    thread: *mut libc::pthread_t,
    _attr: *const std::ffi::c_void,
    start_routine: extern "C" fn(*mut std::ffi::c_void) -> *mut std::ffi::c_void,
    arg: *mut std::ffi::c_void,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let idx = NEXT_WORKER_TLS_IDX.fetch_add(1, Ordering::SeqCst);
    let tls_region = WORKER_TLS_BASE + idx * WORKER_TLS_STRIDE;

    unsafe {
        let mapped = libc::mmap(
            tls_region as *mut std::ffi::c_void,
            WORKER_TLS_STRIDE,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
            -1,
            0,
        );
        let tcb_addr = if mapped != libc::MAP_FAILED {
            let tcb = tls_region + 0x1000;
            *(tcb as *mut usize) = tcb;
            tcb
        } else {
            0x0000_0009_1000_0000
        };

        let ctx = Box::new(GuestThreadBootstrap {
            start_routine,
            arg,
            guest_tls_base: tcb_addr,
        });
        libc::pthread_create(
            thread,
            ptr::null(),
            guest_pthread_trampoline,
            Box::into_raw(ctx) as *mut std::ffi::c_void,
        )
    }
}

pub extern "C" fn sce_pthread_join(thread: libc::pthread_t, value_ptr: *mut *mut std::ffi::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_join(thread, value_ptr) }
}

pub extern "C" fn sce_pthread_mutex_init(mutex: *mut libc::pthread_mutex_t, _attr: *const std::ffi::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_mutex_init(mutex, ptr::null()) }
}

pub extern "C" fn sce_pthread_mutex_lock(mutex: *mut libc::pthread_mutex_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_mutex_lock(mutex) }
}

pub extern "C" fn sce_pthread_mutex_unlock(mutex: *mut libc::pthread_mutex_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_mutex_unlock(mutex) }
}

pub extern "C" fn sce_pthread_cond_init(cond: *mut libc::pthread_cond_t, _attr: *const std::ffi::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_init(cond, ptr::null()) }
}

pub extern "C" fn sce_pthread_cond_destroy(cond: *mut libc::pthread_cond_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_destroy(cond) }
}

pub extern "C" fn sce_pthread_cond_wait(cond: *mut libc::pthread_cond_t, mutex: *mut libc::pthread_mutex_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_wait(cond, mutex) }
}

pub extern "C" fn sce_pthread_cond_signal(cond: *mut libc::pthread_cond_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_signal(cond) }
}

pub extern "C" fn sce_pthread_cond_broadcast(cond: *mut libc::pthread_cond_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_broadcast(cond) }
}
pub extern "C" fn sce_pthread_rwlock_init(rwlock: *mut libc::pthread_rwlock_t, _attr: *const std::ffi::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_init(rwlock, ptr::null()) }
}

pub extern "C" fn sce_pthread_rwlock_destroy(rwlock: *mut libc::pthread_rwlock_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_destroy(rwlock) }
}

pub extern "C" fn sce_pthread_rwlock_rdlock(rwlock: *mut libc::pthread_rwlock_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_rdlock(rwlock) }
}

pub extern "C" fn sce_pthread_rwlock_wrlock(rwlock: *mut libc::pthread_rwlock_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_wrlock(rwlock) }
}

pub extern "C" fn sce_pthread_rwlock_unlock(rwlock: *mut libc::pthread_rwlock_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_unlock(rwlock) }
}

pub extern "C" fn sce_pthread_key_create(
    key: *mut libc::pthread_key_t,
    destructor: Option<unsafe extern "C" fn(*mut std::ffi::c_void)>,
) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_key_create(key, destructor) }
}

pub extern "C" fn sce_pthread_key_delete(key: libc::pthread_key_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_key_delete(key) }
}

pub extern "C" fn sce_pthread_getspecific(key: libc::pthread_key_t) -> *mut std::ffi::c_void {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_getspecific(key) }
}

pub extern "C" fn sce_pthread_setspecific(key: libc::pthread_key_t, value: *const std::ffi::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_setspecific(key, value) }
}

}
#[cfg(unix)]
use unix_lk::*;

#[cfg(target_os = "windows")]
mod win_lk {
    use super::*;
    use std::ffi::c_void;
    use std::os::raw::c_char;

    pub extern "C" fn sce_kernel_map_direct_memory(addr: *mut *mut c_void, len: usize, prot: i32, _flags: i32, dm_start: i64, _align: usize) -> i32 {
        let target = (DIRECT_MEM_BASE + dm_start as usize) as usize;
        unsafe {
            match crate::win32_shim::win_alloc_fixed(target, len, (prot & 0x4) != 0) {
                Some(p) => { if !addr.is_null() { *addr = p; } 0 }
                None => -1,
            }
        }
    }
    pub extern "C" fn sce_kernel_open(_p: *const c_char, _f: i32, _m: u32) -> i32 { -1 }
    pub extern "C" fn sce_kernel_read(_fd: i32, _b: *mut c_void, _n: usize) -> isize { -1 }
    pub extern "C" fn sce_kernel_write(fd: i32, buf: *const c_void, n: usize) -> isize {
        if (fd == 1 || fd == 2) && !buf.is_null() {
            let s = unsafe { std::slice::from_raw_parts(buf as *const u8, n) };
            let _ = std::io::Write::write_all(&mut std::io::stdout(), s);
            return n as isize;
        }
        -1
    }
    pub extern "C" fn sce_kernel_lseek(_fd: i32, _off: i64, _w: i32) -> i64 { -1 }
    pub extern "C" fn sce_kernel_close(_fd: i32) -> i32 { 0 }
    pub extern "C" fn sce_kernel_create_event_flag(ef: *mut usize, _n: *const c_char, _a: u32, init: u64, _p: *const c_void) -> i32 {
        if !ef.is_null() { unsafe { *ef = Box::into_raw(Box::new(std::sync::Mutex::new(init))) as usize; } } 0
    }
    pub extern "C" fn sce_kernel_set_event_flag(ef: usize, pat: u64) -> i32 {
        if ef != 0 { if let Ok(mut g) = unsafe { &*(ef as *const std::sync::Mutex<u64>) }.lock() { *g |= pat; } } 0
    }
    pub extern "C" fn sce_kernel_clear_event_flag(ef: usize, pat: u64) -> i32 {
        if ef != 0 { if let Ok(mut g) = unsafe { &*(ef as *const std::sync::Mutex<u64>) }.lock() { *g &= pat; } } 0
    }
    pub extern "C" fn sce_kernel_wait_event_flag(ef: usize, pat: u64, mode: u32, res: *mut u64, _to: *mut u32) -> i32 {
        if ef == 0 { return -1; }
        let m = unsafe { &*(ef as *const std::sync::Mutex<u64>) };
        loop {
            if let Ok(mut g) = m.lock() {
                let ok = if (mode & 0x02) != 0 { (*g & pat) != 0 } else { (*g & pat) == pat };
                if ok {
                    if !res.is_null() { unsafe { *res = *g; } }
                    if (mode & 0x10) != 0 { *g = 0; } else if (mode & 0x20) != 0 { *g &= !pat; }
                    return 0;
                }
            }
            std::thread::yield_now();
        }
    }
    pub extern "C" fn sce_kernel_poll_event_flag(ef: usize, pat: u64, mode: u32, res: *mut u64) -> i32 {
        if ef == 0 { return -1; }
        let m = unsafe { &*(ef as *const std::sync::Mutex<u64>) };
        if let Ok(g) = m.lock() {
            let ok = if (mode & 0x02) != 0 { (*g & pat) != 0 } else { (*g & pat) == pat };
            if ok { if !res.is_null() { unsafe { *res = *g; } } return 0; }
        }
        -2147352571
    }
    pub extern "C" fn sce_kernel_delete_event_flag(ef: usize) -> i32 {
        if ef != 0 { unsafe { drop(Box::from_raw(ef as *mut std::sync::Mutex<u64>)); } } 0
    }
    pub extern "C" fn sce_kernel_create_sema(s: *mut usize, _n: *const c_char, _a: u32, init: i32, _m: i32, _p: *const c_void) -> i32 {
        if !s.is_null() { unsafe { *s = Box::into_raw(Box::new(std::sync::Mutex::new(init))) as usize; } } 0
    }
    pub extern "C" fn sce_kernel_signal_sema(s: usize, c: i32) -> i32 {
        if s != 0 { if let Ok(mut g) = unsafe { &*(s as *const std::sync::Mutex<i32>) }.lock() { *g += c; } } 0
    }
    pub extern "C" fn sce_kernel_wait_sema(s: usize, c: i32, _to: *mut u32) -> i32 {
        if s == 0 { return -1; }
        let m = unsafe { &*(s as *const std::sync::Mutex<i32>) };
        loop {
            if let Ok(mut g) = m.lock() { if *g >= c { *g -= c; return 0; } }
            std::thread::yield_now();
        }
    }
    pub extern "C" fn sce_kernel_delete_sema(s: usize) -> i32 {
        if s != 0 { unsafe { drop(Box::from_raw(s as *mut std::sync::Mutex<i32>)); } } 0
    }
    pub extern "C" fn sce_pthread_create(t: *mut usize, _a: *const c_void, f: extern "C" fn(*mut c_void) -> *mut c_void, arg: *mut c_void) -> i32 {
        let a = arg as usize;
        let h = std::thread::spawn(move || { let _ = f(a as *mut c_void); });
        if !t.is_null() { unsafe { *t = Box::into_raw(Box::new(h)) as usize; } } 0
    }
    pub extern "C" fn sce_pthread_join(t: usize, _v: *mut *mut c_void) -> i32 {
        if t != 0 { let _ = unsafe { Box::from_raw(t as *mut std::thread::JoinHandle<()>) }.join(); } 0
    }
    pub extern "C" fn sce_pthread_mutex_init(m: *mut usize, _a: *const c_void) -> i32 {
        if !m.is_null() { unsafe { *m = Box::into_raw(Box::new(std::sync::Mutex::new(()))) as usize; } } 0
    }
    pub extern "C" fn sce_pthread_mutex_lock(m: *mut usize) -> i32 {
        if !m.is_null() && unsafe { *m } != 0 { std::mem::forget(unsafe { &*(*m as *const std::sync::Mutex<()>) }.lock()); } 0
    }
    pub extern "C" fn sce_pthread_mutex_unlock(_m: *mut usize) -> i32 { 0 }
    pub extern "C" fn sce_pthread_cond_init(c: *mut usize, _a: *const c_void) -> i32 {
        if !c.is_null() { unsafe { *c = Box::into_raw(Box::new(std::sync::Condvar::new())) as usize; } } 0
    }
    pub extern "C" fn sce_pthread_cond_destroy(c: *mut usize) -> i32 {
        if !c.is_null() && unsafe { *c } != 0 { unsafe { drop(Box::from_raw(*c as *mut std::sync::Condvar)); } } 0
    }
    pub extern "C" fn sce_pthread_cond_wait(_c: *mut usize, _m: *mut usize) -> i32 { std::thread::yield_now(); 0 }
    pub extern "C" fn sce_pthread_cond_signal(c: *mut usize) -> i32 {
        if !c.is_null() && unsafe { *c } != 0 { unsafe { (&*(*c as *const std::sync::Condvar)).notify_one(); } } 0
    }
    pub extern "C" fn sce_pthread_cond_broadcast(c: *mut usize) -> i32 {
        if !c.is_null() && unsafe { *c } != 0 { unsafe { (&*(*c as *const std::sync::Condvar)).notify_all(); } } 0
    }
    pub extern "C" fn sce_pthread_rwlock_init(r: *mut usize, _a: *const c_void) -> i32 {
        if !r.is_null() { unsafe { *r = Box::into_raw(Box::new(std::sync::RwLock::new(()))) as usize; } } 0
    }
    pub extern "C" fn sce_pthread_rwlock_destroy(r: *mut usize) -> i32 {
        if !r.is_null() && unsafe { *r } != 0 { unsafe { drop(Box::from_raw(*r as *mut std::sync::RwLock<()>)); } } 0
    }
    pub extern "C" fn sce_pthread_rwlock_rdlock(_r: *mut usize) -> i32 { 0 }
    pub extern "C" fn sce_pthread_rwlock_wrlock(_r: *mut usize) -> i32 { 0 }
    pub extern "C" fn sce_pthread_rwlock_unlock(_r: *mut usize) -> i32 { 0 }
    pub extern "C" fn sce_pthread_key_create(_k: *mut u32, _d: Option<unsafe extern "C" fn(*mut c_void)>) -> i32 { 0 }
    pub extern "C" fn sce_pthread_key_delete(_k: u32) -> i32 { 0 }
    pub extern "C" fn sce_pthread_getspecific(_k: u32) -> *mut c_void { std::ptr::null_mut() }
    pub extern "C" fn sce_pthread_setspecific(_k: u32, _v: *const c_void) -> i32 { 0 }
}
#[cfg(target_os = "windows")]
use win_lk::*;

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceKernelAllocateDirectMemory", sce_kernel_allocate_direct_memory as *const () as usize);
    handlers.insert("sceKernelMapDirectMemory", sce_kernel_map_direct_memory as *const () as usize);
    handlers.insert("sceKernelOpen", sce_kernel_open as *const () as usize);
    handlers.insert("sceKernelRead", sce_kernel_read as *const () as usize);
    handlers.insert("sceKernelWrite", sce_kernel_write as *const () as usize);
    handlers.insert("sceKernelLseek", sce_kernel_lseek as *const () as usize);
    handlers.insert("sceKernelClose", sce_kernel_close as *const () as usize);
    handlers.insert("sceKernelCreateEventFlag", sce_kernel_create_event_flag as *const () as usize);
    handlers.insert("sceKernelSetEventFlag", sce_kernel_set_event_flag as *const () as usize);
    handlers.insert("sceKernelPollEventFlag", sce_kernel_poll_event_flag as *const () as usize);
    handlers.insert("sceKernelWaitEventFlag", sce_kernel_wait_event_flag as *const () as usize);
    handlers.insert("sceKernelCreateSema", sce_kernel_create_sema as *const () as usize);
    handlers.insert("sceKernelSignalSema", sce_kernel_signal_sema as *const () as usize);
    handlers.insert("sceKernelWaitSema", sce_kernel_wait_sema as *const () as usize);

    handlers.insert("scePthreadCreate", sce_pthread_create as *const () as usize);
    handlers.insert("scePthreadJoin", sce_pthread_join as *const () as usize);
    handlers.insert("scePthreadMutexInit", sce_pthread_mutex_init as *const () as usize);
    handlers.insert("scePthreadMutexLock", sce_pthread_mutex_lock as *const () as usize);
    handlers.insert("scePthreadMutexUnlock", sce_pthread_mutex_unlock as *const () as usize);
    handlers.insert("scePthreadCondInit", sce_pthread_cond_init as *const () as usize);
    handlers.insert("scePthreadCondDestroy", sce_pthread_cond_destroy as *const () as usize);
    handlers.insert("scePthreadCondWait", sce_pthread_cond_wait as *const () as usize);
    handlers.insert("scePthreadCondSignal", sce_pthread_cond_signal as *const () as usize);
    handlers.insert("scePthreadCondBroadcast", sce_pthread_cond_broadcast as *const () as usize);
    handlers.insert("scePthreadRwlockInit", sce_pthread_rwlock_init as *const () as usize);
    handlers.insert("scePthreadRwlockDestroy", sce_pthread_rwlock_destroy as *const () as usize);
    handlers.insert("scePthreadRwlockRdlock", sce_pthread_rwlock_rdlock as *const () as usize);
    handlers.insert("scePthreadRwlockWrlock", sce_pthread_rwlock_wrlock as *const () as usize);
    handlers.insert("scePthreadRwlockUnlock", sce_pthread_rwlock_unlock as *const () as usize);
    handlers.insert("scePthreadKeyCreate", sce_pthread_key_create as *const () as usize);
    handlers.insert("scePthreadKeyDelete", sce_pthread_key_delete as *const () as usize);
    handlers.insert("scePthreadGetspecific", sce_pthread_getspecific as *const () as usize);
    handlers.insert("scePthreadSetspecific", sce_pthread_setspecific as *const () as usize);
}
