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

extern "C" fn sce_kernel_map_direct_memory(
    addr: *mut *mut libc::c_void,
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
        (DIRECT_MEM_BASE + direct_memory_start as usize) as *mut libc::c_void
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

extern "C" fn sce_kernel_open(path: *const libc::c_char, flags: i32, mode: u32) -> i32 {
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

extern "C" fn sce_kernel_read(fd: i32, buf: *mut libc::c_void, nbytes: usize) -> isize {
    let _guard = HostFsGuard::enter();
    unsafe { libc::read(fd, buf, nbytes) }
}

extern "C" fn sce_kernel_write(fd: i32, buf: *const libc::c_void, nbytes: usize) -> isize {
    let _guard = HostFsGuard::enter();
    unsafe { libc::write(fd, buf, nbytes) }
}

extern "C" fn sce_kernel_lseek(fd: i32, offset: i64, whence: i32) -> i64 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::lseek(fd, offset, whence) }
}

extern "C" fn sce_kernel_close(fd: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::close(fd) }
}
extern "C" fn sce_kernel_create_event_flag(
    ef_out: *mut i32,
    _name: *const libc::c_char,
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

extern "C" fn sce_kernel_set_event_flag(ef: i32, bit_pattern: u64) -> i32 {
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

extern "C" fn sce_kernel_poll_event_flag(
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

extern "C" fn sce_kernel_wait_event_flag(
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

extern "C" fn sce_kernel_create_sema(
    sema_out: *mut i32,
    _name: *const libc::c_char,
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

extern "C" fn sce_kernel_signal_sema(sema: i32, signal_count: i32) -> i32 {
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

extern "C" fn sce_kernel_wait_sema(sema: i32, need_count: i32, timeout_us: *mut u32) -> i32 {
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
    start_routine: extern "C" fn(*mut libc::c_void) -> *mut libc::c_void,
    arg: *mut libc::c_void,
    guest_tls_base: usize,
}

extern "C" fn guest_pthread_trampoline(ctx_ptr: *mut libc::c_void) -> *mut libc::c_void {
    unsafe {
        let ctx = Box::from_raw(ctx_ptr as *mut GuestThreadBootstrap);
        activate_guest_fs(ctx.guest_tls_base);
        (ctx.start_routine)(ctx.arg)
    }
}

extern "C" fn sce_pthread_create(
    thread: *mut libc::pthread_t,
    _attr: *const libc::c_void,
    start_routine: extern "C" fn(*mut libc::c_void) -> *mut libc::c_void,
    arg: *mut libc::c_void,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let idx = NEXT_WORKER_TLS_IDX.fetch_add(1, Ordering::SeqCst);
    let tls_region = WORKER_TLS_BASE + idx * WORKER_TLS_STRIDE;

    unsafe {
        let mapped = libc::mmap(
            tls_region as *mut libc::c_void,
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
            Box::into_raw(ctx) as *mut libc::c_void,
        )
    }
}

extern "C" fn sce_pthread_join(thread: libc::pthread_t, value_ptr: *mut *mut libc::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_join(thread, value_ptr) }
}

extern "C" fn sce_pthread_mutex_init(mutex: *mut libc::pthread_mutex_t, _attr: *const libc::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_mutex_init(mutex, ptr::null()) }
}

extern "C" fn sce_pthread_mutex_lock(mutex: *mut libc::pthread_mutex_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_mutex_lock(mutex) }
}

extern "C" fn sce_pthread_mutex_unlock(mutex: *mut libc::pthread_mutex_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_mutex_unlock(mutex) }
}

extern "C" fn sce_pthread_cond_init(cond: *mut libc::pthread_cond_t, _attr: *const libc::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_init(cond, ptr::null()) }
}

extern "C" fn sce_pthread_cond_destroy(cond: *mut libc::pthread_cond_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_destroy(cond) }
}

extern "C" fn sce_pthread_cond_wait(cond: *mut libc::pthread_cond_t, mutex: *mut libc::pthread_mutex_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_wait(cond, mutex) }
}

extern "C" fn sce_pthread_cond_signal(cond: *mut libc::pthread_cond_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_signal(cond) }
}

extern "C" fn sce_pthread_cond_broadcast(cond: *mut libc::pthread_cond_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_cond_broadcast(cond) }
}
extern "C" fn sce_pthread_rwlock_init(rwlock: *mut libc::pthread_rwlock_t, _attr: *const libc::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_init(rwlock, ptr::null()) }
}

extern "C" fn sce_pthread_rwlock_destroy(rwlock: *mut libc::pthread_rwlock_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_destroy(rwlock) }
}

extern "C" fn sce_pthread_rwlock_rdlock(rwlock: *mut libc::pthread_rwlock_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_rdlock(rwlock) }
}

extern "C" fn sce_pthread_rwlock_wrlock(rwlock: *mut libc::pthread_rwlock_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_wrlock(rwlock) }
}

extern "C" fn sce_pthread_rwlock_unlock(rwlock: *mut libc::pthread_rwlock_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_rwlock_unlock(rwlock) }
}

extern "C" fn sce_pthread_key_create(
    key: *mut libc::pthread_key_t,
    destructor: Option<unsafe extern "C" fn(*mut libc::c_void)>,
) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_key_create(key, destructor) }
}

extern "C" fn sce_pthread_key_delete(key: libc::pthread_key_t) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_key_delete(key) }
}

extern "C" fn sce_pthread_getspecific(key: libc::pthread_key_t) -> *mut libc::c_void {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_getspecific(key) }
}

extern "C" fn sce_pthread_setspecific(key: libc::pthread_key_t, value: *const libc::c_void) -> i32 {
    let _guard = HostFsGuard::enter();
    unsafe { libc::pthread_setspecific(key, value) }
}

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
