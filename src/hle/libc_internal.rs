use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const GUEST_HEAP_BASE: usize = 0x0000_0030_0000_0000;
const GUEST_HEAP_SIZE: usize = 0x2000_0000;

static HEAP_INITIALIZED: AtomicBool = AtomicBool::new(false);
static HEAP_OFFSET: AtomicUsize = AtomicUsize::new(0);

fn ensure_guest_heap() {
    if !HEAP_INITIALIZED.swap(true, Ordering::SeqCst) {
        unsafe {
            let ptr = libc::mmap(
                GUEST_HEAP_BASE as *mut libc::c_void,
                GUEST_HEAP_SIZE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
                -1,
                0,
            );
            if ptr == libc::MAP_FAILED {
                panic!("Failed to map 512MB guest heap at {:#x}", GUEST_HEAP_BASE);
            }
        }
    }
}

fn alloc_aligned(size: usize, align: usize) -> *mut libc::c_void {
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
            return data_start as *mut libc::c_void;
        }
    }
}

extern "C" fn sce_malloc(size: usize) -> *mut libc::c_void {
    let _guard = HostFsGuard::enter();
    alloc_aligned(size, 16)
}

extern "C" fn sce_calloc(nmemb: usize, size: usize) -> *mut libc::c_void {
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

extern "C" fn sce_realloc(old_ptr: *mut libc::c_void, new_size: usize) -> *mut libc::c_void {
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

extern "C" fn sce_posix_memalign(memptr: *mut *mut libc::c_void, alignment: usize, size: usize) -> i32 {
    let _guard = HostFsGuard::enter();
    if memptr.is_null() {
        return libc::EINVAL;
    }
    let p = alloc_aligned(size, alignment);
    if p.is_null() {
        return libc::ENOMEM;
    }
    unsafe {
        *memptr = p;
    }
    0
}

extern "C" fn sce_free(_ptr: *mut libc::c_void) {}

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

extern "C" fn sce_strlen(s: *const libc::c_char) -> usize {
    if s.is_null() {
        return 0;
    }
    unsafe { libc::strlen(s) }
}

extern "C" fn sce_strcmp(s1: *const libc::c_char, s2: *const libc::c_char) -> i32 {
    if s1.is_null() || s2.is_null() {
        return 0;
    }
    unsafe { libc::strcmp(s1, s2) }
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
