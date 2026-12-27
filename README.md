# ps5_emu

A cross-platform PlayStation 5 (Prospero) user-mode emulator and Vulkan 1.4 / RDNA 2 runtime written in Rust for **Linux** and **Windows**.

## Key Features
- **PS5 Home Screen UI (`src/gpu/hud.rs`):** Smooth 60+ FPS edge-scrolling carousel with a persistent `RECENT` slot, multi-user profile switcher/renamer, save data manager, and native file browser.
- **Quick-Settings Gear Menu:** Green/Red `ON`/`OFF` toggles for **V-Sync** (with a `60–999` FPS slider and `0 = UNCAPPED` input when off), **Telemetry HUD**, **Display Mode**, and **Audio**.
- **Controller Hub & Calibration (`src/hle/pad.rs`):** Live USB & Bluetooth detection for DualSense, DualShock 4, Xbox, Switch Pro, and HID controllers with stick centering, deadzone tuning, rumble test, and a 2D full-spectrum HSV lightbar color picker.
- **Keyboard Keymap Configurator:** Visual remapper supporting **Nordic QWERTY (SE/NO/DK/FI)** and **US ANSI QWERTY** layouts with persistent bindings.
- **Vulkan 1.4 & RDNA 2 Recompiler (`src/gpu/`):** Translates guest RDNA 2 shaders into SPIR-V 1.3 and executes Gnm PM4 command buffers via Dynamic Rendering.
- **Cross-Platform Kernel & HLE (`src/syscall.rs`, `src/hle/`):** Linux `seccomp-bpf` + `mmap` and Windows Vectored Exception Handling (`VEH`) + `VirtualAlloc` runtime.

## Building & Installing
- **Linux:** Run `./install.sh` to build in release mode and create Desktop and Application Menu shortcuts.
- **Windows:** Run `install_windows.bat` (with Rust + SDL3 via `vcpkg`) to build `ps5_emu.exe` and create `PS5_EMU.lnk` on the Desktop.
- **Direct Boot:** `cargo run --release ./games/ps5_breakout.elf`
