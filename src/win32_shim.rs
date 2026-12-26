use std::ffi::c_void;
use std::ptr;

pub const MEM_COMMIT: u32 = 0x0000_1000;
pub const MEM_RESERVE: u32 = 0x0000_2000;
pub const PAGE_READWRITE: u32 = 0x04;
pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;

#[link(name = "kernel32")]
extern "system" {
    pub fn VirtualAlloc(lpAddress: *mut c_void, dwSize: usize, flAllocationType: u32, flProtect: u32) -> *mut c_void;
    pub fn VirtualProtect(lpAddress: *mut c_void, dwSize: usize, flNewProtect: u32, lpflOldProtect: *mut u32) -> i32;
    pub fn GetCurrentProcessId() -> u32;
    pub fn Sleep(dwMilliseconds: u32);
}

pub unsafe fn win_alloc_fixed(addr: usize, len: usize, exec: bool) -> Option<*mut c_void> {
    let prot = if exec { PAGE_EXECUTE_READWRITE } else { PAGE_READWRITE };
    let p = VirtualAlloc(addr as *mut c_void, len, MEM_RESERVE | MEM_COMMIT, prot);
    if !p.is_null() {
        return Some(p);
    }
    let fallback = VirtualAlloc(ptr::null_mut(), len, MEM_RESERVE | MEM_COMMIT, prot);
    if fallback.is_null() { None } else { Some(fallback) }
}
