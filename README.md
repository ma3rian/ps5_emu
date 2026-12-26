# ps5_emu — Native Linux x86-64 PlayStation 5 Emulator (Vulkan 1.4)

`ps5_emu` is a native Linux x86-64 PlayStation 5 (Prospero) user-mode emulator and High-Level Emulation (HLE) runtime written in Rust, powered by **Vulkan 1.4** (`ash`) and **SDL3**.

## Architecture Overview

* **Prospero Loader & Virtual Memory (`src/main.rs`, `src/loader.rs`, `src/dynlib.rs`):**
  * Unpacks PS5 `.pkg`, `.self`, and 64-bit Prospero `.elf` executables into guest virtual memory (`0x8_0000_0000`).
  * Isolates per-thread `PT_TLS` segments (`0x9_1000_0000+`) and dynamically links `PT_SCE_DYNLIBDATA` and standard ELF relocations against a 42,997-entry Sony NID database (`nids.json`).
* **Kernel Syscall Trapping & Synchronization (`src/syscall.rs`, `src/hle/libkernel.rs`):**
  * Uses a guest-address-restricted `seccomp-bpf` (`SIGSYS`) filter (`0x8 <= RIP_hi < 0x100`) with atomic host/guest `FS` base swapping.
  * Emulates Direct Memory allocation (`0x20_0000_0000`), `scePthreadCreate` with isolated per-thread guest `PT_TLS`, EventFlags, Semaphores, and Mutexes.
* **Sony Runtime HLE (`src/hle/`):**
  * `libc_internal.rs`: 512 MB guest heap (`0x30_0000_0000`), memory/string routines, and C math intrinsics (`sinf`, `cosf`, `sincosf`, `sqrtf`).
  * `fios2.rs`: Sony File I/O Scheduler (`sceFiosFHOpenSync`, `sceFiosFHReadSync`, `sceFiosFHWriteSync`) mapping `/app0/` to `./game_data/` and `/savedata0/` to `./save_data/`.
  * `video_out.rs`, `audio_out.rs`, `pad.rs`, `gnm_driver.rs`, `system_service.rs`: Vulkan 1.4 swapchain presentation, 48 kHz SDL3 stereo audio, DualSense/keyboard input, PM4 command submission, and `SystemService` / `SaveData` / `NpManager` stubs.
* **GPU, Shader Recompiler & Live Telemetry (`src/gpu/`):**
  * `mod.rs` & `texture.rs`: Vulkan 1.4 dynamic rendering pipeline cache, `D32_SFLOAT` depth buffer, `RGBA8` texture + linear sampler descriptor sets, and deadlock-free dynamic swapchain resizing.
  * `pm4.rs` & `shader_recompiler.rs`: PM4 Type-3 command processor and live AMD RDNA 2 (`VOP1`, `VOP2`, `VOP3`, `VOPC`, `MIMG` `IMAGE_SAMPLE`, `EXP`) to SPIR-V 1.3 compiler.
  * `hud.rs`: Built-in 8x8 bitmap telemetry overlay showing live FPS, frame time, PM4 draw calls, cached pipelines, and NID stats.

## Building & Running

