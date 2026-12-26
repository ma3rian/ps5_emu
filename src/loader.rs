use byteorder::{BigEndian, LittleEndian, ReadBytesExt};
use std::fs;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const PKG_MAGIC: u32 = 0x7F43_4E54;
const PS5_PKG_MAGIC: u32 = 0x7F46_4948;
const SELF_MAGIC: u32 = 0x1D3D_154F;
const ELF_MAGIC: u32 = 0x7F45_4C46;

pub fn scan_ps5_binaries(dirs: &[&Path]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in dirs {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    let lower = ext.to_ascii_lowercase();
                    if matches!(lower.as_str(), "elf" | "self" | "pkg" | "bin") {
                        found.push(path);
                    }
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

pub fn interactive_pick_binary(search_dir: Option<&Path>) -> Result<String, Box<dyn std::error::Error>> {
    let _ = fs::create_dir_all("./games");
    let candidates = if let Some(dir) = search_dir {
        scan_ps5_binaries(&[dir])
    } else {
        scan_ps5_binaries(&[Path::new("."), Path::new("./games")])
    };

    println!("\n========================================================");
    println!("         ps5_emu — PlayStation 5 Game Launcher");
    println!("========================================================");
    println!("  [0] Built-in Software Framebuffer Demo (--demo)");

    for (idx, path) in candidates.iter().enumerate() {
        let size_kb = fs::metadata(path).map(|m| m.len() / 1024).unwrap_or(0);
        println!("  [{}] {} ({} KB)", idx + 1, path.display(), size_kb);
    }

    if candidates.is_empty() {
        println!("\n  (Tip: Place .elf, .self, or .pkg files in ./ or ./games/)");
    }

    print!("\nSelect title number [0-{}]: ", candidates.len());
    io::stdout().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let choice: usize = input.trim().parse().unwrap_or(0);

    if choice == 0 || choice > candidates.len() {
        Ok("--demo".to_string())
    } else {
        Ok(candidates[choice - 1].to_string_lossy().into_owned())
    }
}

pub fn load_ps5_executable(input_path: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let data = fs::read(input_path)?;
    if data.len() < 16 {
        return Err("File too small to be a valid PS5 executable or package".into());
    }

    let mut cur = Cursor::new(&data);
    let magic_be = cur.read_u32::<BigEndian>()?;

    match magic_be {
        ELF_MAGIC => {
            println!("[Loader] Detected raw 64-bit Prospero ELF ({} bytes)", data.len());
            Ok(data)
        }
        SELF_MAGIC => {
            println!("[Loader] Detected Sony SELF container ({} bytes), locating embedded ELF...", data.len());
            extract_elf_from_self(&data)
        }
        PKG_MAGIC => {
            println!("[Loader] Detected CNT PKG container ({} bytes), unpacking entries...", data.len());
            extract_pkg_and_eboot(&data, Path::new("./game_data"))
        }
        PS5_PKG_MAGIC => {
            println!("[Loader] Detected PS5 FIH PKG container ({} bytes), scanning for unencrypted ELF...", data.len());
            extract_ps5_fih_pkg(&data, Path::new("./game_data"))
        }
        _ => Err(format!("Unsupported PS5 file magic: {:#010x}", magic_be).into()),
    }
}

fn extract_ps5_fih_pkg(pkg_data: &[u8], out_dir: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let _ = fs::create_dir_all(out_dir);
    for offset in (0..pkg_data.len().saturating_sub(64)).step_by(16) {
        if &pkg_data[offset..offset + 4] == b"ELF" && pkg_data[offset + 4] == 2 {
            println!("[PS5 PKG] Found unencrypted 64-bit Prospero ELF at offset {:#x}", offset);
            return Ok(pkg_data[offset..].to_vec());
        }
    }
    let local_eboot = out_dir.join("eboot.bin");
    if local_eboot.exists() {
        if let Ok(buf) = fs::read(&local_eboot) {
            if buf.starts_with(b"ELF") {
                return Ok(buf);
            }
            if let Ok(extracted) = extract_elf_from_self(&buf) {
                return Ok(extracted);
            }
        }
    }
    Err("PS5 FIH PKG is PFS/AES-encrypted (or a delta .update.pkg patch). Provide a decrypted eboot.bin ELF dump to boot.".into())
}

fn extract_elf_from_self(self_data: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    for offset in (0..self_data.len().saturating_sub(64)).step_by(16) {
        if &self_data[offset..offset + 4] == b"\x7FELF" && self_data[offset + 4] == 2 {
            println!("[Loader] Extracted embedded 64-bit ELF from SELF at offset {:#x}", offset);
            return Ok(self_data[offset..].to_vec());
        }
    }
    Err("No unencrypted 64-bit ELF found inside SELF (requires decrypted FSELF/eboot.bin)".into())
}

fn extract_pkg_and_eboot(pkg_data: &[u8], out_dir: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    fs::create_dir_all(out_dir)?;
    let mut cur = Cursor::new(pkg_data);
    cur.seek(SeekFrom::Start(0x10))?;
    let entry_count = cur.read_u32::<BigEndian>()? as usize;
    cur.seek(SeekFrom::Start(0x18))?;
    let table_offset = cur.read_u32::<BigEndian>()? as u64;

    println!("[PKG] Entry count: {}, Entry table offset: {:#x}", entry_count, table_offset);
    let mut eboot_elf: Option<Vec<u8>> = None;

    for i in 0..entry_count {
        let entry_pos = table_offset + (i as u64) * 32;
        if entry_pos + 32 > pkg_data.len() as u64 {
            break;
        }
        cur.seek(SeekFrom::Start(entry_pos))?;
        let id = cur.read_u32::<BigEndian>()?;
        let _filename_offset = cur.read_u32::<BigEndian>()?;
        let _flags1 = cur.read_u32::<BigEndian>()?;
        let _flags2 = cur.read_u32::<BigEndian>()?;
        let data_offset = cur.read_u32::<BigEndian>()? as usize;
        let data_size = cur.read_u32::<BigEndian>()? as usize;

        if data_offset + data_size <= pkg_data.len() && data_size > 0 {
            let mut slice = &pkg_data[data_offset..data_offset + data_size];
            let out_name = match id {
                0x1000 => "param.json".to_string(),
                0x1200 => "icon0.png".to_string(),
                0x1220 => "pic0.png".to_string(),
                other => format!("entry_{:#x}.bin", other),
            };
            let _ = fs::write(out_dir.join(&out_name), slice);

            if slice.len() >= 4 && (&slice[0..4] == b"\x7FELF" || slice.read_u32::<LittleEndian>().unwrap_or(0) == 0x1D3D_154F) {
                println!("[PKG] Found executable entry {:#x} ({} bytes)", id, data_size);
                let raw_slice = &pkg_data[data_offset..data_offset + data_size];
                if raw_slice.starts_with(b"\x7FELF") {
                    eboot_elf = Some(raw_slice.to_vec());
                } else if let Ok(extracted) = extract_elf_from_self(raw_slice) {
                    eboot_elf = Some(extracted);
                }
            }
        }
    }

    if eboot_elf.is_none() {
        let local_eboot = out_dir.join("eboot.bin");
        if local_eboot.exists() {
            let mut f = fs::File::open(local_eboot)?;
            let mut buf = Vec::new();
            f.read_to_end(&mut buf)?;
            if buf.starts_with(b"\x7FELF") {
                eboot_elf = Some(buf);
            } else {
                eboot_elf = extract_elf_from_self(&buf).ok();
            }
        }
    }

    eboot_elf.ok_or_else(|| "PKG unpacked to ./game_data/, but no decrypted eboot.bin ELF was found".into())
}
