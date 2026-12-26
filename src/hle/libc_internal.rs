use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

const GUEST_HEAP_BASE: usize = 0x0000_0030_0000_0000;
const GUEST_HEAP_SIZE: usize = 0x2000_0000;

static HEAP_INITIALIZED: AtomicBool = AtomicBool::new(false);
static HEAP_OFFSET: AtomicUsize = AtomicUsize::new(0);

fn ensure_guest_heap() {
    if !HEAP_INITIALIZED.swap(true, Ordering::SeqCst) {
        unsafe {
            #[cfg(unix)]
            let ptr = libc::mmap(
                GUEST_HEAP_BASE as *mut std::ffi::c_void,
                GUEST_HEAP_SIZE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
                -1,
                0,
            );
            #[cfg(target_os = "windows")]
            let ptr = crate::win32_shim::win_alloc_fixed(GUEST_HEAP_BASE, GUEST_HEAP_SIZE, false)
                .unwrap_or(std::ptr::null_mut());
            #[cfg(unix)]
            let failed = ptr == libc::MAP_FAILED;
            #[cfg(target_os = "windows")]
            let failed = ptr.is_null();
            if failed {
                panic!("Failed to map 512MB guest heap at {:#x}", GUEST_HEAP_BASE);
            }
        }
    }
}

fn alloc_aligned(size: usize, align: usize) -> *mut std::ffi::c_void {
    ensure_guest_heap();
    let a = align.max(16);
    let total = size.max(16) + 16;
    loop {
        let cur = HEAP_OFFSET.load(Ordering::SeqCst);
        let data_start = (GUEST_HEAP_BASE + cur + 16 + a - 1) & !(a - 1);
        let next_off = (data_start - GUEST_HEAP_BASE) + size.max(16);
        if next_off > GUEST_HEAP_SIZE {
            return ptr::null_mut();
        }
        if HEAP_OFFSET
            .compare_exchange(cur, next_off, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            unsafe {
                *((data_start - 16) as *mut usize) = total;
            }
            return data_start as *mut std::ffi::c_void;
        }
    }
}

extern "C" fn sce_malloc(size: usize) -> *mut std::ffi::c_void {
    let _guard = HostFsGuard::enter();
    alloc_aligned(size, 16)
}

extern "C" fn sce_calloc(nmemb: usize, size: usize) -> *mut std::ffi::c_void {
    let _guard = HostFsGuard::enter();
    let total = nmemb.saturating_mul(size);
    let p = alloc_aligned(total, 16);
    if !p.is_null() {
        unsafe {
            ptr::write_bytes(p as *mut u8, 0, total);
        }
    }
    p
}

extern "C" fn sce_realloc(old_ptr: *mut std::ffi::c_void, new_size: usize) -> *mut std::ffi::c_void {
    let _guard = HostFsGuard::enter();
    if old_ptr.is_null() {
        return alloc_aligned(new_size, 16);
    }
    let old_addr = old_ptr as usize;
    let old_size = if old_addr >= GUEST_HEAP_BASE + 16 && old_addr < GUEST_HEAP_BASE + GUEST_HEAP_SIZE {
        unsafe { *((old_addr - 16) as *const usize) }.saturating_sub(16)
    } else {
        0
    };
    let new_ptr = alloc_aligned(new_size, 16);
    if !new_ptr.is_null() && old_size > 0 {
        unsafe {
            ptr::copy_nonoverlapping(old_ptr as *const u8, new_ptr as *mut u8, old_size.min(new_size));
        }
    }
    new_ptr
}

extern "C" fn sce_posix_memalign(memptr: *mut *mut std::ffi::c_void, alignment: usize, size: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    if memptr.is_null() {
        return 22;
    }
    let p = alloc_aligned(size, alignment);
    if p.is_null() {
        return 12;
    }
    unsafe {
        *memptr = p;
    }
    0
}

extern "C" fn sce_free(_ptr: *mut std::ffi::c_void) {}

extern "C" fn cxx_operator_new_aligned(size: usize, align: usize) -> *mut std::ffi::c_void {
    let _guard = HostFsGuard::enter();
    alloc_aligned(size, align)
}

extern "C" fn cxx_operator_delete_sized(_ptr: *mut std::ffi::c_void, _size: usize) {}

extern "C" fn cxx_pure_virtual() -> ! {
    let _guard = HostFsGuard::enter();
    eprintln!("[C++ ABI] Pure virtual function called (__cxa_pure_virtual)!");
    unsafe { std::process::exit(1) }
}

extern "C" fn cxx_atexit(_func: usize, _arg: usize, _dso_handle: usize) -> i32 {
    0
}

extern "C" fn cxx_guard_acquire(guard_obj: *mut u8) -> i32 {
    if guard_obj.is_null() {
        return 0;
    }
    let flag = unsafe { &*(guard_obj as *const AtomicU8) };
    if flag.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
        1
    } else {
        0
    }
}

extern "C" fn cxx_guard_release(guard_obj: *mut u8) {
    if !guard_obj.is_null() {
        let flag = unsafe { &*(guard_obj as *const AtomicU8) };
        flag.store(2, Ordering::SeqCst);
    }
}

extern "C" fn cxx_guard_abort(guard_obj: *mut u8) {
    if !guard_obj.is_null() {
        let flag = unsafe { &*(guard_obj as *const AtomicU8) };
        flag.store(0, Ordering::SeqCst);
    }
}

extern "C" fn cxx_allocate_exception(thrown_size: usize) -> *mut std::ffi::c_void {
    let _guard = HostFsGuard::enter();
    let raw = alloc_aligned(thrown_size + 128, 16) as *mut u8;
    if raw.is_null() {
        ptr::null_mut()
    } else {
        unsafe { raw.add(128) as *mut std::ffi::c_void }
    }
}

extern "C" fn cxx_free_exception(_thrown_obj: *mut std::ffi::c_void) {}

extern "C" fn cxx_throw(thrown_obj: *mut std::ffi::c_void, tinfo: usize, _dest: usize) -> ! {
    let _guard = HostFsGuard::enter();
    eprintln!(
        "[C++ ABI] Uncaught C++ exception thrown (obj={:#x}, typeinfo={:#x})",
        thrown_obj as usize, tinfo
    );
    unsafe { std::process::exit(1) }
}

extern "C" fn cxx_begin_catch(unwind_arg: *mut std::ffi::c_void) -> *mut std::ffi::c_void {
    unwind_arg
}

extern "C" fn cxx_end_catch() {}

extern "C" fn cxx_dynamic_cast(
    sub: *const std::ffi::c_void,
    _src_type: usize,
    _dst_type: usize,
    _src2dst_offset: isize,
) -> *const std::ffi::c_void {
    sub
}
extern "C" fn sce_memcpy(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    if !dst.is_null() && !src.is_null() && n > 0 {
        unsafe {
            ptr::copy_nonoverlapping(src, dst, n);
        }
    }
    dst
}

extern "C" fn sce_memmove(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    if !dst.is_null() && !src.is_null() && n > 0 {
        unsafe {
            ptr::copy(src, dst, n);
        }
    }
    dst
}

extern "C" fn sce_memset(dst: *mut u8, c: i32, n: usize) -> *mut u8 {
    if !dst.is_null() && n > 0 {
        unsafe {
            ptr::write_bytes(dst, c as u8, n);
        }
    }
    dst
}

extern "C" fn sce_memcmp(s1: *const u8, s2: *const u8, n: usize) -> i32 {
    if s1.is_null() || s2.is_null() || n == 0 {
        return 0;
    }
    unsafe {
        let a = std::slice::from_raw_parts(s1, n);
        let b = std::slice::from_raw_parts(s2, n);
        for i in 0..n {
            if a[i] != b[i] {
                return (a[i] as i32) - (b[i] as i32);
            }
        }
    }
    0
}

extern "C" fn sce_strlen(s: *const std::os::raw::c_char) -> usize {
    if s.is_null() {
        return 0;
    }
    unsafe { std::ffi::CStr::from_ptr(s).to_bytes().len() }
}

extern "C" fn sce_strcmp(s1: *const std::os::raw::c_char, s2: *const std::os::raw::c_char) -> i32 {
    if s1.is_null() || s2.is_null() {
        return 0;
    }
    unsafe { match std::ffi::CStr::from_ptr(s1).to_bytes().cmp(std::ffi::CStr::from_ptr(s2).to_bytes()) { std::cmp::Ordering::Less => -1, std::cmp::Ordering::Equal => 0, std::cmp::Ordering::Greater => 1 } }
}

extern "C" fn sce_sinf(x: f32) -> f32 { x.sin() }
extern "C" fn sce_cosf(x: f32) -> f32 { x.cos() }
extern "C" fn sce_sincosf(x: f32, sinp: *mut f32, cosp: *mut f32) {
    let (s, c) = x.sin_cos();
    unsafe {
        if !sinp.is_null() {
            *sinp = s;
        }
        if !cosp.is_null() {
            *cosp = c;
        }
    }
}
extern "C" fn sce_tanf(x: f32) -> f32 { x.tan() }
extern "C" fn sce_sqrtf(x: f32) -> f32 { x.sqrt() }
extern "C" fn sce_atan2f(y: f32, x: f32) -> f32 { y.atan2(x) }
extern "C" fn sce_powf(x: f32, y: f32) -> f32 { x.powf(y) }
extern "C" fn sce_expf(x: f32) -> f32 { x.exp() }
extern "C" fn sce_logf(x: f32) -> f32 { x.ln() }
extern "C" fn sce_floorf(x: f32) -> f32 { x.floor() }
extern "C" fn sce_ceilf(x: f32) -> f32 { x.ceil() }

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("malloc", sce_malloc as *const () as usize);
    handlers.insert("calloc", sce_calloc as *const () as usize);
    handlers.insert("realloc", sce_realloc as *const () as usize);
    handlers.insert("posix_memalign", sce_posix_memalign as *const () as usize);
    handlers.insert("free", sce_free as *const () as usize);

    // C++ operator new / delete (Itanium C++ ABI mangled symbols)
    handlers.insert("_Znwm", sce_malloc as *const () as usize);
    handlers.insert("_Znam", sce_malloc as *const () as usize);
    handlers.insert("_ZnwmSt11align_val_t", cxx_operator_new_aligned as *const () as usize);
    handlers.insert("_ZnamSt11align_val_t", cxx_operator_new_aligned as *const () as usize);
    handlers.insert("_ZdlPv", sce_free as *const () as usize);
    handlers.insert("_ZdaPv", sce_free as *const () as usize);
    handlers.insert("_ZdlPvm", cxx_operator_delete_sized as *const () as usize);
    handlers.insert("_ZdaPvm", cxx_operator_delete_sized as *const () as usize);

    // Itanium C++ ABI runtime, static guards, exceptions & RTTI
    handlers.insert("__cxa_pure_virtual", cxx_pure_virtual as *const () as usize);
    handlers.insert("__cxa_atexit", cxx_atexit as *const () as usize);
    handlers.insert("__cxa_guard_acquire", cxx_guard_acquire as *const () as usize);
    handlers.insert("__cxa_guard_release", cxx_guard_release as *const () as usize);
    handlers.insert("__cxa_guard_abort", cxx_guard_abort as *const () as usize);
    handlers.insert("__cxa_allocate_exception", cxx_allocate_exception as *const () as usize);
    handlers.insert("__cxa_free_exception", cxx_free_exception as *const () as usize);
    handlers.insert("__cxa_throw", cxx_throw as *const () as usize);
    handlers.insert("__cxa_begin_catch", cxx_begin_catch as *const () as usize);
    handlers.insert("__cxa_end_catch", cxx_end_catch as *const () as usize);
    handlers.insert("__dynamic_cast", cxx_dynamic_cast as *const () as usize);

    handlers.insert("memcpy", sce_memcpy as *const () as usize);
    handlers.insert("memmove", sce_memmove as *const () as usize);
    handlers.insert("memset", sce_memset as *const () as usize);
    handlers.insert("memcmp", sce_memcmp as *const () as usize);
    handlers.insert("strlen", sce_strlen as *const () as usize);
    handlers.insert("strcmp", sce_strcmp as *const () as usize);
    handlers.insert("sinf", sce_sinf as *const () as usize);
    handlers.insert("cosf", sce_cosf as *const () as usize);
    handlers.insert("sincosf", sce_sincosf as *const () as usize);
    handlers.insert("tanf", sce_tanf as *const () as usize);
    handlers.insert("sqrtf", sce_sqrtf as *const () as usize);
    handlers.insert("atan2f", sce_atan2f as *const () as usize);
    handlers.insert("powf", sce_powf as *const () as usize);
    handlers.insert("expf", sce_expf as *const () as usize);
    handlers.insert("logf", sce_logf as *const () as usize);
    handlers.insert("floorf", sce_floorf as *const () as usize);
    handlers.insert("ceilf", sce_ceilf as *const () as usize);
}
