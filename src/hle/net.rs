use crate::syscall::HostFsGuard;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SceNetSockaddrIn {
    pub sin_len: u8,
    pub sin_family: u8,
    pub sin_port: u16,
    pub sin_addr: u32,
    pub sin_zero: [u8; 8],
}

static SOCKET_MAP: OnceLock<Mutex<HashMap<i32, i32>>> = OnceLock::new();
static NEXT_SCE_SOCK: AtomicI32 = AtomicI32::new(10);

fn sockets() -> &'static Mutex<HashMap<i32, i32>> {
    SOCKET_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn to_host_sockaddr(addr: *const SceNetSockaddrIn) -> Option<libc::sockaddr_in> {
    if addr.is_null() {
        return None;
    }
    unsafe {
        let guest = *addr;
        let mut host: libc::sockaddr_in = std::mem::zeroed();
        host.sin_family = libc::AF_INET as u16;
        host.sin_port = guest.sin_port;
        host.sin_addr = libc::in_addr { s_addr: guest.sin_addr };
        Some(host)
    }
}

extern "C" fn sce_net_init() -> i32 {
    let _guard = HostFsGuard::enter();
    println!("[libSceNet] sceNetInit() -> OK");
    0
}

extern "C" fn sce_net_term() -> i32 {
    let _guard = HostFsGuard::enter();
    0
}

extern "C" fn sce_net_pool_create(
    _name: *const libc::c_char,
    size: i32,
    _flags: i32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    println!("[libSceNet] sceNetPoolCreate(size={}) -> pool 1", size);
    1
}

extern "C" fn sce_net_pool_destroy(_memid: i32) -> i32 {
    0
}

extern "C" fn sce_net_socket(
    _name: *const libc::c_char,
    domain: i32,
    sock_type: i32,
    protocol: i32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let host_domain = if domain == 2 { libc::AF_INET } else { domain };
    let host_type = match sock_type {
        1 => libc::SOCK_STREAM,
        2 => libc::SOCK_DGRAM,
        _ => sock_type,
    };
    let fd = unsafe { libc::socket(host_domain, host_type, protocol) };
    if fd < 0 {
        return -2143223800;
    }
    let sce_id = NEXT_SCE_SOCK.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut map) = sockets().lock() {
        map.insert(sce_id, fd);
    }
    println!("[libSceNet] sceNetSocket() -> sce_id {} (host fd {})", sce_id, fd);
    sce_id
}

extern "C" fn sce_net_connect(
    s: i32,
    addr: *const SceNetSockaddrIn,
    _addrlen: u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let Some(host_addr) = to_host_sockaddr(addr) else {
        return -2143223806;
    };
    let fd = sockets().lock().ok().and_then(|m| m.get(&s).copied()).unwrap_or(-1);
    if fd < 0 {
        return -2143223799;
    }
    let res = unsafe {
        libc::connect(
            fd,
            &host_addr as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as u32,
        )
    };
    if res < 0 { -2143223747 } else { 0 }
}

extern "C" fn sce_net_bind(
    s: i32,
    addr: *const SceNetSockaddrIn,
    _addrlen: u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let Some(host_addr) = to_host_sockaddr(addr) else {
        return -2143223806;
    };
    let fd = sockets().lock().ok().and_then(|m| m.get(&s).copied()).unwrap_or(-1);
    if fd < 0 {
        return -2143223799;
    }
    let res = unsafe {
        libc::bind(
            fd,
            &host_addr as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as u32,
        )
    };
    if res < 0 { -2143223760 } else { 0 }
}

extern "C" fn sce_net_listen(s: i32, backlog: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    let fd = sockets().lock().ok().and_then(|m| m.get(&s).copied()).unwrap_or(-1);
    if fd < 0 {
        return -2143223799;
    }
    let res = unsafe { libc::listen(fd, backlog) };
    if res < 0 { -2143223786 } else { 0 }
}

extern "C" fn sce_net_accept(
    s: i32,
    addr: *mut SceNetSockaddrIn,
    addrlen: *mut u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let fd = sockets().lock().ok().and_then(|m| m.get(&s).copied()).unwrap_or(-1);
    if fd < 0 {
        return -2143223799;
    }
    let mut host_addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut host_len = std::mem::size_of::<libc::sockaddr_in>() as u32;
    let client_fd = unsafe {
        libc::accept(
            fd,
            &mut host_addr as *mut libc::sockaddr_in as *mut libc::sockaddr,
            &mut host_len,
        )
    };
    if client_fd < 0 {
        return -2143223773;
    }
    if !addr.is_null() {
        unsafe {
            (*addr).sin_len = 16;
            (*addr).sin_family = 2;
            (*addr).sin_port = host_addr.sin_port;
            (*addr).sin_addr = host_addr.sin_addr.s_addr;
        }
    }
    if !addrlen.is_null() {
        unsafe {
            *addrlen = 16;
        }
    }
    let sce_id = NEXT_SCE_SOCK.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut map) = sockets().lock() {
        map.insert(sce_id, client_fd);
    }
    sce_id
}

extern "C" fn sce_net_send(
    s: i32,
    buf: *const u8,
    len: usize,
    flags: i32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let fd = sockets().lock().ok().and_then(|m| m.get(&s).copied()).unwrap_or(-1);
    if fd < 0 || buf.is_null() {
        return -2143223799;
    }
    let n = unsafe { libc::send(fd, buf as *const libc::c_void, len, flags) };
    if n < 0 { -2143223773 } else { n as i32 }
}

extern "C" fn sce_net_recv(
    s: i32,
    buf: *mut u8,
    len: usize,
    flags: i32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let fd = sockets().lock().ok().and_then(|m| m.get(&s).copied()).unwrap_or(-1);
    if fd < 0 || buf.is_null() {
        return -2143223799;
    }
    let n = unsafe { libc::recv(fd, buf as *mut libc::c_void, len, flags) };
    if n < 0 { -2143223773 } else { n as i32 }
}

extern "C" fn sce_net_socket_close(s: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    if let Ok(mut map) = sockets().lock() {
        if let Some(fd) = map.remove(&s) {
            unsafe {
                libc::close(fd);
            }
        }
    }
    0
}

extern "C" fn sce_net_ctl_init() -> i32 {
    0
}

extern "C" fn sce_net_ctl_term() {}

extern "C" fn sce_net_ctl_get_state(state_out: *mut i32) -> i32 {
    if !state_out.is_null() {
        unsafe {
            // 3 = SCE_NET_CTL_STATE_IPOBTAINED (Online)
            *state_out = 3;
        }
    }
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceNetInit", sce_net_init as *const () as usize);
    handlers.insert("sceNetTerm", sce_net_term as *const () as usize);
    handlers.insert("sceNetPoolCreate", sce_net_pool_create as *const () as usize);
    handlers.insert("sceNetPoolDestroy", sce_net_pool_destroy as *const () as usize);
    handlers.insert("sceNetSocket", sce_net_socket as *const () as usize);
    handlers.insert("sceNetConnect", sce_net_connect as *const () as usize);
    handlers.insert("sceNetBind", sce_net_bind as *const () as usize);
    handlers.insert("sceNetListen", sce_net_listen as *const () as usize);
    handlers.insert("sceNetAccept", sce_net_accept as *const () as usize);
    handlers.insert("sceNetSend", sce_net_send as *const () as usize);
    handlers.insert("sceNetRecv", sce_net_recv as *const () as usize);
    handlers.insert("sceNetSocketClose", sce_net_socket_close as *const () as usize);
    handlers.insert("sceNetCtlInit", sce_net_ctl_init as *const () as usize);
    handlers.insert("sceNetCtlTerm", sce_net_ctl_term as *const () as usize);
    handlers.insert("sceNetCtlGetState", sce_net_ctl_get_state as *const () as usize);
}

use std::sync::atomic::AtomicUsize;
static LOCAL_PROFILE_IDX: AtomicUsize = AtomicUsize::new(0);

pub fn current_profile_label() -> &'static str {
    match LOCAL_PROFILE_IDX.load(Ordering::Relaxed) % 3 {
        0 => "PLAYER 1 (LOCAL LAN)",
        1 => "HOMEBREW DEV (OFFLINE)",
        _ => "GUEST USER (LOCAL LAN)",
    }
}

pub fn cycle_local_profile() {
    LOCAL_PROFILE_IDX.fetch_add(1, Ordering::SeqCst);
    println!("[Profile/Net] Switched active local profile -> {}", current_profile_label());
}
