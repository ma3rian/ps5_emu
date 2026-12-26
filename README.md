# ps5_emu

A high-performance PlayStation 5 (Prospero) user-mode emulator and Vulkan 1.4 / RDNA 2 runtime written in Rust.

## Architecture

- **Binary Loader & Dynamic Linker (`src/loader.rs`, `src/dynlib.rs`)**:
  - Parses `.pkg` archives, `.self` (Signed ELF), and standard 64-bit Prospero `.elf` executables.
  - Maps `PT_LOAD` segments into the canonical PS5 user-space virtual address range (`0x8_0000_0000+`) and initializes `PT_TLS` thread-local storage.
  - Resolves dynamic imports and `sceKernelDlsym` lookups against a 42,997-entry Sony NID database (`nids.json`).
- **Kernel Syscall Interceptor & HLE (`src/syscall.rs`, `src/hle/`)**:
  - Uses Linux `seccomp-bpf` (`SIGSYS`) to intercept raw FreeBSD/Orbis `syscall` instructions and atomically swap host/guest `FS` segment registers.
  - Implements `libkernel` Direct Memory (`0x20_0000_0000`), `scePthreadCreate` with isolated per-thread guest `PT_TLS`, EventFlags, Semaphores, Mutexes, Condition Variables, RW-locks, and Thread-Specific Keys.
  - Provides Itanium C++ ABI runtime support (`operator new`/`delete`, `__cxa_guard_*`, `__dynamic_cast`, exception/RTTI stubs), `/app0/` & `/savedata0/` file I/O (`libSceFios2`), DualSense input/rumble/LED (`libScePad`), and an 8-port 48 kHz stereo audio mixer (`libSceAudioOut`).
- **Vulkan 1.4 GPU & RDNA 2 Shader Recompiler (`src/gpu/`)**:
  - Translates guest RDNA 2 vertex, fragment, and compute shaders into SPIR-V 1.3 bytecode with automatic caching.
  - Executes Gnm PM4 command buffers (`IT_DRAW_INDEX_AUTO`, `IT_DRAW_INDEX_2`, `IT_DISPATCH_DIRECT`, `IT_SET_SH_REG`, `IT_SET_CONTEXT_REG`) via Vulkan 1.4 Dynamic Rendering, `D32_SFLOAT` depth buffering, `RGBA8` texture sampling (`IMAGE_SAMPLE`), and alpha blending.
  - Includes a hardware-accelerated PlayStation 5 Title Picker UI and real-time telemetry HUD.

## Controls & Hotkeys

| Input / Hotkey | Action |
| :--- | :--- |
| **Up / Down (`W`/`S` or D-Pad)** | Navigate titles in the graphical launcher |
| **Enter / Space / Cross (`X`) / Click** | Boot selected PS5 ELF / SELF / PKG |
| **F1** or **Tab** | Toggle live Vulkan 1.4 telemetry HUD |
| **F2** | Toggle V-Sync (`FIFO` vs `IMMEDIATE` unlocked FPS) |
| **F11** or **Alt + Enter** | Toggle borderless fullscreen |
| **F12** | Capture lossless BMP screenshot to `./screenshots/` |

## Building & Running

