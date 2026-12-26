use crate::hle::global_registry;
use byteorder::{LittleEndian, ReadBytesExt};
use goblin::elf::{program_header::PT_DYNAMIC, Elf};
use std::ffi::CStr;
use std::io::Cursor;

pub const PT_SCE_DYNLIBDATA: u32 = 0x6100_0000;

const DT_NULL: u64 = 0;
const DT_SCE_STRTAB: u64 = 0x6100_0035;
const DT_SCE_STRSZ: u64 = 0x6100_0037;
const DT_SCE_SYMTAB: u64 = 0x6100_0039;
const DT_SCE_SYMTABSZ: u64 = 0x6100_003f;
const DT_SCE_JMPREL: u64 = 0x6100_0029;
const DT_SCE_PLTRELSZ: u64 = 0x6100_002d;
const DT_SCE_RELA: u64 = 0x6100_002f;
const DT_SCE_RELASZ: u64 = 0x6100_0031;

const R_X86_64_GLOB_DAT: u32 = 6;
const R_X86_64_JUMP_SLOT: u32 = 7;
const R_X86_64_RELATIVE: u32 = 8;

#[derive(Default, Debug)]
struct SceDynInfo {
    strtab_off: usize,
    strtab_sz: usize,
    symtab_off: usize,
    symtab_sz: usize,
    jmprel_off: usize,
    pltrel_sz: usize,
    rela_off: usize,
    rela_sz: usize,
}

pub fn link_sce_dynlib(elf: &Elf, binary_data: &[u8], base_addr: usize) {
    let registry = global_registry();

    let dynlib_ph = match elf.program_headers.iter().find(|ph| ph.p_type == PT_SCE_DYNLIBDATA) {
        Some(ph) => ph,
        None => {
            println!("[DynLib] No PT_SCE_DYNLIBDATA; resolving standard ELF dynsyms/pltrelocs...");
            for reloc in elf.pltrelocs.iter().chain(elf.dynrels.iter()) {
                let target_addr = (base_addr + reloc.r_offset as usize) as *mut usize;
                match reloc.r_type {
                    R_X86_64_RELATIVE => {
                        let resolved = (base_addr as isize + reloc.r_addend.unwrap_or(0) as isize) as usize;
                        unsafe {
                            *target_addr = resolved;
                        }
                    }
                    R_X86_64_JUMP_SLOT | R_X86_64_GLOB_DAT => {
                        if let Some(sym) = elf.dynsyms.get(reloc.r_sym) {
                            if let Some(name) = elf.dynstrtab.get_at(sym.st_name) {
                                let resolved_fn = registry.resolve(name);
                                unsafe {
                                    *target_addr = resolved_fn;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
    };

    let dynamic_ph = match elf.program_headers.iter().find(|ph| ph.p_type == PT_DYNAMIC) {
        Some(ph) => ph,
        None => {
            println!("[DynLib] No PT_DYNAMIC segment found.");
            return;
        }
    };

    let dynlib_start = dynlib_ph.p_offset as usize;
    let dynlib_end = dynlib_start + dynlib_ph.p_filesz as usize;
    let dynlib_bytes = &binary_data[dynlib_start..dynlib_end];

    let dyn_start = dynamic_ph.p_offset as usize;
    let dyn_end = dyn_start + dynamic_ph.p_filesz as usize;
    let mut cursor = Cursor::new(&binary_data[dyn_start..dyn_end]);

    let mut info = SceDynInfo::default();
    while let (Ok(tag), Ok(val)) = (cursor.read_u64::<LittleEndian>(), cursor.read_u64::<LittleEndian>()) {
        if tag == DT_NULL {
            break;
        }
        match tag {
            DT_SCE_STRTAB => info.strtab_off = val as usize,
            DT_SCE_STRSZ => info.strtab_sz = val as usize,
            DT_SCE_SYMTAB => info.symtab_off = val as usize,
            DT_SCE_SYMTABSZ => info.symtab_sz = val as usize,
            DT_SCE_JMPREL => info.jmprel_off = val as usize,
            DT_SCE_PLTRELSZ => info.pltrel_sz = val as usize,
            DT_SCE_RELA => info.rela_off = val as usize,
            DT_SCE_RELASZ => info.rela_sz = val as usize,
            _ => {}
        }
    }

    println!("[DynLib] Parsed Sony dynamic info: {:?}", info);

    let tables = [
        (info.rela_off, info.rela_sz, "RELA"),
        (info.jmprel_off, info.pltrel_sz, "JMPREL"),
    ];

    for (table_off, table_sz, label) in tables {
        if table_sz == 0 {
            continue;
        }
        println!("[DynLib] Processing {} table ({} entries)...", label, table_sz / 24);
        let mut r_cur = Cursor::new(&dynlib_bytes[table_off..table_off + table_sz]);

        while (r_cur.position() as usize) < table_sz {
            let r_offset = r_cur.read_u64::<LittleEndian>().unwrap() as usize;
            let r_info = r_cur.read_u64::<LittleEndian>().unwrap();
            let r_addend = r_cur.read_i64::<LittleEndian>().unwrap() as isize;

            let r_sym = (r_info >> 32) as usize;
            let r_type = (r_info & 0xffff_ffff) as u32;
            let target_addr = (base_addr + r_offset) as *mut usize;

            match r_type {
                R_X86_64_RELATIVE => {
                    let resolved = (base_addr as isize + r_addend) as usize;
                    unsafe {
                        *target_addr = resolved;
                    }
                }
                R_X86_64_JUMP_SLOT | R_X86_64_GLOB_DAT => {
                    let sym_entry_off = info.symtab_off + r_sym * 24;
                    let mut s_cur = Cursor::new(&dynlib_bytes[sym_entry_off..sym_entry_off + 24]);
                    let st_name = s_cur.read_u32::<LittleEndian>().unwrap() as usize;

                    let str_ptr = unsafe { dynlib_bytes.as_ptr().add(info.strtab_off + st_name) as *const std::os::raw::c_char };
                    let sym_name = unsafe { CStr::from_ptr(str_ptr).to_string_lossy() };

                    let resolved_fn = registry.resolve(&sym_name);
                    unsafe {
                        *target_addr = resolved_fn;
                    }
                }
                _ => {
                    println!("  [DynLib] Skipping unhandled relocation type {} at offset {:#x}", r_type, r_offset);
                }
            }
        }
    }
}
