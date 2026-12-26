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

### Prerequisites
- **OS:** Linux x86_64 (with `seccomp` support)
- **GPU:** Vulkan 1.3 / 1.4 compatible discrete GPU with Dynamic Rendering support
- **Build Tools:** Rust (`cargo` / `rustc`), SDL3 development libraries, and Clang/LLD (optional, for compiling PS5 `.c` homebrew)

### Clone, Build & Launch
```bash
git clone https://github.com
cd ps5_emu
./install.sh
```
This builds `ps5_emu` in release mode and creates a **PS5_EMU** shortcut on your Desktop and in your Linux Application Menu.

### Running PS5 Binaries
- **System Launcher:** Place unencrypted `.elf`, `.self`, or `.pkg` files in `./games/` and run `cargo run --release` to pick a title with keyboard, mouse, or a DualSense controller.
- **Direct Boot:** Pass a binary path directly on the command line:
  ```bash
  cargo run --release ./games/ps5_breakout.elf
  ```
- **Return to Launcher:** Press `Esc` or the DualSense PS button while in-game.

### Compiling Included Homebrew Tests
```bash
clang -c -target x86_64-sie-ps5 -fPIC -fno-stack-protector -O2 ps5_breakout.c -o ps5_breakout.o
ld.lld -m elf_x86_64 -pie --unresolved-symbols=ignore-all ps5_breakout.o -L\$HOME/ps5-sdk/target/lib -lkernel -lSceVideoOut -lScePad -lSceAudioOut -o ./games/ps5_breakout.elf
```
