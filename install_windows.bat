@echo off
setlocal
cd /d "%~dp0"
echo === Building ps5_emu.exe (Release) ===
if not exist games mkdir games
if not exist game_data mkdir game_data
if not exist save_data mkdir save_data
if not exist screenshots mkdir screenshots
cargo build --release
if errorlevel 1 exit /b 1

echo === Creating Desktop Shortcut ===
powershell -NoProfile -Command "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut([Environment]::GetFolderPath(\x27Desktop\x27) + \x27\PS5_EMU.lnk\x27); $s.TargetPath = \x27%~dp0target\release\ps5_emu.exe\x27; $s.WorkingDirectory = \x27%~dp0\x27; $s.Description = \x27PlayStation 5 Emulator & Vulkan 1.4 Runtime\x27; $s.Save()"
echo === Installed! Shortcut created on Desktop: PS5_EMU.lnk ===
pause
