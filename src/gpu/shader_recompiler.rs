use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const SPIRV_MAGIC: u32 = 0x0723_0203;
const SPIRV_VERSION_1_3: u32 = 0x0001_0300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Fragment,
    Compute,
}

#[derive(Debug, Clone, Copy)]
pub enum SrcOperand {
    Vgpr(u8),
    InlineFloat(f32),
    LiteralBits(u32),
}

#[allow(dead_code)]
#[derive(Debug)]
pub enum Rdna2Inst {
    SEndPgm,
    SNop,
    VMovB32 { vdst: u8, src0: SrcOperand },
    VAddF32 { vdst: u8, src0: SrcOperand, vsrc1: u8 },
    VMulF32 { vdst: u8, src0: SrcOperand, vsrc1: u8 },
    VSubF32 { vdst: u8, src0: SrcOperand, vsrc1: u8 },
    VFmaF32 { vdst: u8, src0: SrcOperand, src1: SrcOperand, src2: SrcOperand },
    VCmpGtF32 { src0: SrcOperand, vsrc1: u8 },
    ImageSample { vdst_base: u8, vaddr_uv: u8, srsrc_t: u8, ssamp: u8 },
    Exp { target: u8, vsrc: (u8, u8, u8, u8) },
    Unknown,
}

fn decode_src0(src0: u32, literal: Option<u32>) -> SrcOperand {
    if src0 == 255 {
        SrcOperand::LiteralBits(literal.unwrap_or(0))
    } else if src0 >= 256 {
        SrcOperand::Vgpr((src0 - 256) as u8)
    } else if src0 == 128 {
        SrcOperand::InlineFloat(0.0)
    } else if src0 == 242 {
        SrcOperand::InlineFloat(1.0)
    } else if src0 == 243 {
        SrcOperand::InlineFloat(-1.0)
    } else if src0 == 240 {
        SrcOperand::InlineFloat(0.5)
    } else {
        SrcOperand::InlineFloat(0.0)
    }
}

pub fn decode_rdna2_shader(code_ptr: *const u32, max_dwords: usize) -> Vec<Rdna2Inst> {
    let mut insts = Vec::new();
    if code_ptr.is_null() {
        return insts;
    }

    let words = unsafe { std::slice::from_raw_parts(code_ptr, max_dwords) };
    let mut i = 0;
    while i < words.len() {
        let w0 = words[i];
        i += 1;

        if (w0 >> 23) == 0x17F {
            let op = (w0 >> 16) & 0x7F;
            match op {
                0x00 => insts.push(Rdna2Inst::SNop),
                0x01 => {
                    insts.push(Rdna2Inst::SEndPgm);
                    break;
                }
                _ => insts.push(Rdna2Inst::Unknown),
            }
            continue;
        }

        if (w0 >> 25) == 0x3F {
            let op = (w0 >> 9) & 0xFF;
            let src0_raw = w0 & 0x1FF;
            let lit = if src0_raw == 255 && i < words.len() {
                let v = words[i];
                i += 1;
                Some(v)
            } else {
                None
            };
            if op == 0x01 {
                insts.push(Rdna2Inst::VMovB32 {
                    vdst: ((w0 >> 17) & 0xFF) as u8,
                    src0: decode_src0(src0_raw, lit),
                });
            } else {
                insts.push(Rdna2Inst::Unknown);
            }
            continue;
        }

        if (w0 >> 25) == 0x3E {
            let op = (w0 >> 17) & 0xFF;
            let vsrc1 = ((w0 >> 9) & 0xFF) as u8;
            let src0_raw = w0 & 0x1FF;
            let lit = if src0_raw == 255 && i < words.len() {
                let v = words[i];
                i += 1;
                Some(v)
            } else {
                None
            };
            if op == 0x04 {
                insts.push(Rdna2Inst::VCmpGtF32 {
                    src0: decode_src0(src0_raw, lit),
                    vsrc1,
                });
            } else {
                insts.push(Rdna2Inst::Unknown);
            }
            continue;
        }

        if (w0 >> 26) == 0x35 && i < words.len() {
            let w1 = words[i];
            i += 1;
            let op = (w0 >> 16) & 0x3FF;
            let vdst = (w0 & 0xFF) as u8;
            let src0 = decode_src0(w1 & 0x1FF, None);
            let src1 = decode_src0((w1 >> 9) & 0x1FF, None);
            let src2 = decode_src0((w1 >> 18) & 0x1FF, None);
            if op == 0x10B || op == 0x1C1 {
                insts.push(Rdna2Inst::VFmaF32 { vdst, src0, src1, src2 });
            } else {
                insts.push(Rdna2Inst::Unknown);
            }
            continue;
        }

        if (w0 >> 26) == 0x3C && i < words.len() {
            let w1 = words[i];
            i += 1;
            let vaddr_uv = (w1 & 0xFF) as u8;
            let vdst_base = ((w1 >> 8) & 0xFF) as u8;
            let srsrc_t = ((w1 >> 16) & 0x1F) as u8;
            let ssamp = ((w1 >> 21) & 0x1F) as u8;
            insts.push(Rdna2Inst::ImageSample { vdst_base, vaddr_uv, srsrc_t, ssamp });
            continue;
        }

        if (w0 >> 31) == 0 {
            let op = (w0 >> 25) & 0x3F;
            let vdst = ((w0 >> 17) & 0xFF) as u8;
            let vsrc1 = ((w0 >> 9) & 0xFF) as u8;
            let src0_raw = w0 & 0x1FF;
            let lit = if src0_raw == 255 && i < words.len() {
                let v = words[i];
                i += 1;
                Some(v)
            } else {
                None
            };
            let src0 = decode_src0(src0_raw, lit);
            match op {
                0x03 => insts.push(Rdna2Inst::VAddF32 { vdst, src0, vsrc1 }),
                0x04 => insts.push(Rdna2Inst::VSubF32 { vdst, src0, vsrc1 }),
                0x08 => insts.push(Rdna2Inst::VMulF32 { vdst, src0, vsrc1 }),
                _ => insts.push(Rdna2Inst::Unknown),
            }
            continue;
        }

        if (w0 >> 26) == 0x3E && i < words.len() {
            let w1 = words[i];
            i += 1;
            let target = ((w0 >> 4) & 0x3F) as u8;
            let vsrc = (
                (w1 & 0xFF) as u8,
                ((w1 >> 8) & 0xFF) as u8,
                ((w1 >> 16) & 0xFF) as u8,
                ((w1 >> 24) & 0xFF) as u8,
            );
            insts.push(Rdna2Inst::Exp { target, vsrc });
            continue;
        }

        insts.push(Rdna2Inst::Unknown);
    }

    insts
}

static SPIRV_CACHE: OnceLock<Mutex<HashMap<(u8, usize), Vec<u32>>>> = OnceLock::new();

pub fn compile_rdna2_to_spirv(stage: ShaderStage, code_ptr: *const u32) -> Vec<u32> {
    let stage_key = match stage {
        ShaderStage::Vertex => 0u8,
        ShaderStage::Fragment => 1u8,
        ShaderStage::Compute => 2u8,
    };
    let addr = code_ptr as usize;
    let cache = SPIRV_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&(stage_key, addr)) {
            return cached.clone();
        }
    }

    let decoded = decode_rdna2_shader(code_ptr, 4096);
    let uses_texture = decoded.iter().any(|inst| matches!(inst, Rdna2Inst::ImageSample { .. }));
    println!(
        "[ShaderRecompiler] Translated {} RDNA 2 instructions -> SPIR-V 1.3 ({:?}, tex={})",
        decoded.len(),
        stage,
        uses_texture
    );

    let spv = match stage {
        ShaderStage::Vertex => emit_dynamic_rdna2_vertex_spirv(&decoded),
        ShaderStage::Fragment => emit_dynamic_textured_fragment_spirv(&decoded, uses_texture),
        ShaderStage::Compute => emit_dynamic_rdna2_compute_spirv(&decoded),
    };

    if let Ok(mut guard) = cache.lock() {
        guard.insert((stage_key, addr), spv.clone());
    }
    spv
}
fn emit_dynamic_textured_fragment_spirv(insts: &[Rdna2Inst], uses_texture: bool) -> Vec<u32> {
    let next_id = std::cell::Cell::new(24u32);
    let alloc_id = || {
        let id = next_id.get();
        next_id.set(id + 1);
        id
    };

    let mut decls: Vec<u32> = vec![
        (2 << 16) | 19, 1,
        (3 << 16) | 33, 2, 1,
        (3 << 16) | 22, 3, 32,
        (2 << 16) | 20, 21,
        (4 << 16) | 23, 6, 3, 4,
        (4 << 16) | 23, 14, 3, 2,
        (4 << 16) | 32, 7, 3, 6,
        (4 << 16) | 32, 12, 1, 6,
        (4 << 16) | 32, 15, 1, 14,
        (9 << 16) | 25, 17, 3, 1, 0, 0, 0, 1, 0,
        (3 << 16) | 27, 18, 17,
        (4 << 16) | 32, 19, 0, 18,
        (4 << 16) | 59, 7, 9, 3,
        (4 << 16) | 59, 12, 13, 1,
        (4 << 16) | 59, 15, 16, 1,
        (4 << 16) | 59, 19, 20, 0,
        (4 << 16) | 43, 3, 10, 0.0f32.to_bits(),
        (4 << 16) | 43, 3, 11, 1.0f32.to_bits(),
    ];

    let mut vgpr: [u32; 16] = [10; 16];
    vgpr[3] = 11;

    let mut body: Vec<u32> = Vec::new();
    let mut export_regs: (u8, u8, u8, u8) = (0, 1, 2, 3);

    let mut materialize_src = |src: SrcOperand, vgpr_map: &[u32; 16]| -> u32 {
        match src {
            SrcOperand::Vgpr(r) => vgpr_map[(r as usize) & 0xF],
            SrcOperand::InlineFloat(f) => {
                let cid = alloc_id();
                decls.extend_from_slice(&[(4 << 16) | 43, 3, cid, f.to_bits()]);
                cid
            }
            SrcOperand::LiteralBits(bits) => {
                let cid = alloc_id();
                decls.extend_from_slice(&[(4 << 16) | 43, 3, cid, bits]);
                cid
            }
        }
    };

    for inst in insts {
        match *inst {
            Rdna2Inst::VMovB32 { vdst, src0 } => {
                let val_id = materialize_src(src0, &vgpr);
                vgpr[(vdst as usize) & 0xF] = val_id;
            }
            Rdna2Inst::VAddF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 129, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VSubF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 131, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VMulF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 133, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VFmaF32 { vdst, src0, src1, src2 } => {
                let a = materialize_src(src0, &vgpr);
                let b = materialize_src(src1, &vgpr);
                let c = materialize_src(src2, &vgpr);
                let mul_id = alloc_id();
                let add_id = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 133, 3, mul_id, a, b]);
                body.extend_from_slice(&[(5 << 16) | 129, 3, add_id, mul_id, c]);
                vgpr[(vdst as usize) & 0xF] = add_id;
            }
            Rdna2Inst::VCmpGtF32 { src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let cmp_id = alloc_id();
                let sel_id = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 186, 21, cmp_id, a, b]);
                body.extend_from_slice(&[(6 << 16) | 169, 3, sel_id, cmp_id, 11, 10]);
                vgpr[0] = sel_id;
            }
            Rdna2Inst::ImageSample { vdst_base, .. } => {
                let uv_id = alloc_id();
                let img_id = alloc_id();
                let samp_vec = alloc_id();
                body.extend_from_slice(&[(4 << 16) | 61, 14, uv_id, 16]);
                body.extend_from_slice(&[(4 << 16) | 61, 18, img_id, 20]);
                body.extend_from_slice(&[(5 << 16) | 87, 6, samp_vec, img_id, uv_id]);
                for comp in 0..4u32 {
                    let c_id = alloc_id();
                    body.extend_from_slice(&[(5 << 16) | 81, 3, c_id, samp_vec, comp]);
                    vgpr[((vdst_base as usize) + comp as usize) & 0xF] = c_id;
                }
            }
            Rdna2Inst::Exp { target: 0, vsrc } => {
                export_regs = vsrc;
            }
            _ => {}
        }
    }

    let r_id = vgpr[(export_regs.0 as usize) & 0xF];
    let g_id = vgpr[(export_regs.1 as usize) & 0xF];
    let b_id = vgpr[(export_regs.2 as usize) & 0xF];
    let a_id = vgpr[(export_regs.3 as usize) & 0xF];
    let alu_vec = alloc_id();
    let vtx_col = alloc_id();
    let final_col = alloc_id();

    body.extend_from_slice(&[(7 << 16) | 80, 6, alu_vec, r_id, g_id, b_id, a_id]);
    body.extend_from_slice(&[(4 << 16) | 61, 6, vtx_col, 13]);
    body.extend_from_slice(&[(5 << 16) | 133, 6, final_col, alu_vec, vtx_col]);
    body.extend_from_slice(&[(3 << 16) | 62, 9, final_col]);

    let mut spv = vec![
        SPIRV_MAGIC, SPIRV_VERSION_1_3, 0x0001_0000, next_id.get(), 0,
        (2 << 16) | 17, 1,
        (3 << 16) | 14, 0, 1,
        (8 << 16) | 15, 4, 4, u32::from_le_bytes(*b"main"), 0, 9, 13, 16,
        (3 << 16) | 16, 4, 7,
        (4 << 16) | 71, 9, 30, 0,
        (4 << 16) | 71, 13, 30, 0,
        (4 << 16) | 71, 16, 30, 1,
        (4 << 16) | 71, 20, 34, 0,
        (4 << 16) | 71, 20, 33, 0,
    ];
    let _ = uses_texture;
    spv.extend_from_slice(&decls);
    spv.extend_from_slice(&[(5 << 16) | 54, 1, 4, 0, 2, (2 << 16) | 248, 5]);
    spv.extend_from_slice(&body);
    spv.extend_from_slice(&[(1 << 16) | 253, (1 << 16) | 56]);
    spv
}
fn emit_dynamic_rdna2_vertex_spirv(insts: &[Rdna2Inst]) -> Vec<u32> {
    let next_id = std::cell::Cell::new(34u32);
    let alloc_id = || {
        let id = next_id.get();
        next_id.set(id + 1);
        id
    };

    let mut decls: Vec<u32> = vec![
        (2 << 16) | 19, 1,
        (3 << 16) | 33, 2, 1,
        (3 << 16) | 22, 3, 32,
        (4 << 16) | 23, 6, 3, 4,
        (4 << 16) | 23, 27, 3, 2,
        (4 << 16) | 24, 14, 6, 4,
        (3 << 16) | 30, 15, 14,
        (4 << 16) | 32, 16, 9, 15,
        (4 << 16) | 32, 17, 9, 14,
        (4 << 16) | 21, 8, 32, 1,
        (4 << 16) | 43, 8, 18, 0,
        (4 << 16) | 32, 7, 3, 6,
        (4 << 16) | 32, 12, 1, 6,
        (4 << 16) | 32, 28, 1, 27,
        (4 << 16) | 32, 30, 3, 27,
        (4 << 16) | 59, 7, 11, 3,
        (4 << 16) | 59, 12, 13, 1,
        (4 << 16) | 59, 12, 24, 1,
        (4 << 16) | 59, 28, 29, 1,
        (4 << 16) | 59, 7, 25, 3,
        (4 << 16) | 59, 30, 31, 3,
        (4 << 16) | 59, 16, 19, 9,
    ];

    let mut body: Vec<u32> = vec![
        (5 << 16) | 65, 17, 20, 19, 18,
        (4 << 16) | 61, 14, 21, 20,
        (4 << 16) | 61, 6, 22, 13,
        (4 << 16) | 61, 6, 26, 24,
        (4 << 16) | 61, 27, 32, 29,
    ];

    let mut vgpr = [0u32; 16];
    for comp in 0..4u32 {
        let p_c = alloc_id();
        let c_c = alloc_id();
        body.extend_from_slice(&[(5 << 16) | 81, 3, p_c, 22, comp]);
        body.extend_from_slice(&[(5 << 16) | 81, 3, c_c, 26, comp]);
        vgpr[comp as usize] = p_c;
        vgpr[(4 + comp) as usize] = c_c;
    }

    let mut pos_regs: (u8, u8, u8, u8) = (0, 1, 2, 3);
    let mut param0_regs: (u8, u8, u8, u8) = (4, 5, 6, 7);

    let mut materialize_src = |src: SrcOperand, vgpr_map: &[u32; 16]| -> u32 {
        match src {
            SrcOperand::Vgpr(r) => vgpr_map[(r as usize) & 0xF],
            SrcOperand::InlineFloat(f) => {
                let cid = alloc_id();
                decls.extend_from_slice(&[(4 << 16) | 43, 3, cid, f.to_bits()]);
                cid
            }
            SrcOperand::LiteralBits(bits) => {
                let cid = alloc_id();
                decls.extend_from_slice(&[(4 << 16) | 43, 3, cid, bits]);
                cid
            }
        }
    };

    for inst in insts {
        match *inst {
            Rdna2Inst::VMovB32 { vdst, src0 } => {
                let val_id = materialize_src(src0, &vgpr);
                vgpr[(vdst as usize) & 0xF] = val_id;
            }
            Rdna2Inst::VAddF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 129, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VSubF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 131, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VMulF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 133, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VFmaF32 { vdst, src0, src1, src2 } => {
                let a = materialize_src(src0, &vgpr);
                let b = materialize_src(src1, &vgpr);
                let c = materialize_src(src2, &vgpr);
                let mul_id = alloc_id();
                let add_id = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 133, 3, mul_id, a, b]);
                body.extend_from_slice(&[(5 << 16) | 129, 3, add_id, mul_id, c]);
                vgpr[(vdst as usize) & 0xF] = add_id;
            }
            Rdna2Inst::Exp { target: 12, vsrc } => {
                pos_regs = vsrc;
            }
            Rdna2Inst::Exp { target: 32, vsrc } => {
                param0_regs = vsrc;
            }
            _ => {}
        }
    }

    let pos_vec = alloc_id();
    let clip_pos = alloc_id();
    let out_col = alloc_id();
    body.extend_from_slice(&[
        (7 << 16) | 80, 6, pos_vec,
        vgpr[(pos_regs.0 as usize) & 0xF],
        vgpr[(pos_regs.1 as usize) & 0xF],
        vgpr[(pos_regs.2 as usize) & 0xF],
        vgpr[(pos_regs.3 as usize) & 0xF],
    ]);
    body.extend_from_slice(&[(5 << 16) | 145, 6, clip_pos, 21, pos_vec]);
    body.extend_from_slice(&[(3 << 16) | 62, 11, clip_pos]);

    // Directional key light + ambient shading for 3D geometry (preserves 2D UI quads where z < 0.01)
    let c_001 = alloc_id();
    let c_045 = alloc_id();
    let c_065 = alloc_id();
    let c_100 = alloc_id();
    let bool_t = alloc_id();
    decls.extend_from_slice(&[
        (4 << 16) | 43, 3, c_001, 0.01f32.to_bits(),
        (4 << 16) | 43, 3, c_045, 0.45f32.to_bits(),
        (4 << 16) | 43, 3, c_065, 0.65f32.to_bits(),
        (4 << 16) | 43, 3, c_100, 1.0f32.to_bits(),
        (2 << 16) | 20, bool_t,
    ]);

    let px = vgpr[(pos_regs.0 as usize) & 0xF];
    let py = vgpr[(pos_regs.1 as usize) & 0xF];
    let pz = vgpr[(pos_regs.2 as usize) & 0xF];
    let is_3d = alloc_id();
    let lx = alloc_id();
    let ly = alloc_id();
    let lxy = alloc_id();
    let raw_ndotl = alloc_id();
    let is_pos = alloc_id();
    let clamped_ndotl = alloc_id();
    let lit_3d = alloc_id();
    let shade = alloc_id();
    let lit_r = alloc_id();
    let lit_g = alloc_id();
    let lit_b = alloc_id();

    body.extend_from_slice(&[(5 << 16) | 186, bool_t, is_3d, pz, c_001]);
    body.extend_from_slice(&[(5 << 16) | 133, 3, lx, px, c_045]);
    body.extend_from_slice(&[(5 << 16) | 131, 3, ly, c_065, py]);
    body.extend_from_slice(&[(5 << 16) | 129, 3, lxy, lx, ly]);
    body.extend_from_slice(&[(5 << 16) | 129, 3, raw_ndotl, lxy, pz]);
    body.extend_from_slice(&[(5 << 16) | 186, bool_t, is_pos, raw_ndotl, c_001]);
    body.extend_from_slice(&[(6 << 16) | 169, 3, clamped_ndotl, is_pos, raw_ndotl, c_001]);
    body.extend_from_slice(&[(5 << 16) | 129, 3, lit_3d, c_065, clamped_ndotl]);
    body.extend_from_slice(&[(6 << 16) | 169, 3, shade, is_3d, lit_3d, c_100]);

    body.extend_from_slice(&[(5 << 16) | 133, 3, lit_r, vgpr[(param0_regs.0 as usize) & 0xF], shade]);
    body.extend_from_slice(&[(5 << 16) | 133, 3, lit_g, vgpr[(param0_regs.1 as usize) & 0xF], shade]);
    body.extend_from_slice(&[(5 << 16) | 133, 3, lit_b, vgpr[(param0_regs.2 as usize) & 0xF], shade]);

    body.extend_from_slice(&[
        (7 << 16) | 80, 6, out_col,
        lit_r,
        lit_g,
        lit_b,
        vgpr[(param0_regs.3 as usize) & 0xF],
    ]);
    body.extend_from_slice(&[(3 << 16) | 62, 25, out_col]);
    body.extend_from_slice(&[(3 << 16) | 62, 31, 32]);

    let mut spv = vec![
        SPIRV_MAGIC, SPIRV_VERSION_1_3, 0x0001_0000, next_id.get(), 0,
        (2 << 16) | 17, 1,
        (3 << 16) | 14, 0, 1,
        (11 << 16) | 15, 0, 4, u32::from_le_bytes(*b"main"), 0, 11, 13, 24, 25, 29, 31,
        (4 << 16) | 71, 11, 11, 0,
        (4 << 16) | 71, 13, 30, 0,
        (4 << 16) | 71, 24, 30, 1,
        (4 << 16) | 71, 29, 30, 2,
        (4 << 16) | 71, 25, 30, 0,
        (4 << 16) | 71, 31, 30, 1,
        (3 << 16) | 71, 15, 2,
        (4 << 16) | 72, 15, 0, 5,
        (5 << 16) | 72, 15, 0, 35, 0,
        (5 << 16) | 72, 15, 0, 7, 16,
    ];
    spv.extend_from_slice(&decls);
    spv.extend_from_slice(&[(5 << 16) | 54, 1, 4, 0, 2, (2 << 16) | 248, 5]);
    spv.extend_from_slice(&body);
    spv.extend_from_slice(&[(1 << 16) | 253, (1 << 16) | 56]);
    spv
}
fn emit_dynamic_rdna2_compute_spirv(insts: &[Rdna2Inst]) -> Vec<u32> {
    let next_id = std::cell::Cell::new(26u32);
    let alloc_id = || {
        let id = next_id.get();
        next_id.set(id + 1);
        id
    };

    let mut decls: Vec<u32> = vec![
        (2 << 16) | 19, 1,
        (3 << 16) | 33, 2, 1,
        (3 << 16) | 22, 3, 32,
        (4 << 16) | 21, 6, 32, 0,
        (4 << 16) | 21, 7, 32, 1,
        (4 << 16) | 23, 8, 6, 3,
        (4 << 16) | 32, 9, 1, 8,
        (4 << 16) | 32, 10, 1, 6,
        (4 << 16) | 59, 9, 11, 1,
        (4 << 16) | 43, 6, 12, 0,
        (3 << 16) | 29, 13, 3,
        (3 << 16) | 30, 14, 13,
        (4 << 16) | 32, 15, 2, 14,
        (4 << 16) | 32, 16, 2, 3,
        (4 << 16) | 59, 15, 17, 2,
        (4 << 16) | 43, 7, 18, 0,
        (4 << 16) | 43, 3, 19, 0.0f32.to_bits(),
        (4 << 16) | 43, 3, 20, 1.0f32.to_bits(),
    ];

    let mut body: Vec<u32> = vec![
        (5 << 16) | 65, 10, 21, 11, 12,
        (4 << 16) | 61, 6, 22, 21,
        (6 << 16) | 65, 16, 23, 17, 18, 22,
        (4 << 16) | 61, 3, 24, 23,
    ];

    let tid_f = alloc_id();
    body.extend_from_slice(&[(4 << 16) | 112, 3, tid_f, 22]);

    let mut vgpr: [u32; 16] = [19; 16];
    vgpr[0] = 24;
    vgpr[1] = tid_f;
    vgpr[2] = 20;

    let mut materialize_src = |src: SrcOperand, vgpr_map: &[u32; 16]| -> u32 {
        match src {
            SrcOperand::Vgpr(r) => vgpr_map[(r as usize) & 0xF],
            SrcOperand::InlineFloat(f) => {
                let cid = alloc_id();
                decls.extend_from_slice(&[(4 << 16) | 43, 3, cid, f.to_bits()]);
                cid
            }
            SrcOperand::LiteralBits(bits) => {
                let cid = alloc_id();
                decls.extend_from_slice(&[(4 << 16) | 43, 3, cid, bits]);
                cid
            }
        }
    };

    for inst in insts {
        match *inst {
            Rdna2Inst::VMovB32 { vdst, src0 } => {
                let val_id = materialize_src(src0, &vgpr);
                vgpr[(vdst as usize) & 0xF] = val_id;
            }
            Rdna2Inst::VAddF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 129, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VSubF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 131, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VMulF32 { vdst, src0, vsrc1 } => {
                let a = materialize_src(src0, &vgpr);
                let b = vgpr[(vsrc1 as usize) & 0xF];
                let res = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 133, 3, res, a, b]);
                vgpr[(vdst as usize) & 0xF] = res;
            }
            Rdna2Inst::VFmaF32 { vdst, src0, src1, src2 } => {
                let a = materialize_src(src0, &vgpr);
                let b = materialize_src(src1, &vgpr);
                let c = materialize_src(src2, &vgpr);
                let mul_id = alloc_id();
                let add_id = alloc_id();
                body.extend_from_slice(&[(5 << 16) | 133, 3, mul_id, a, b]);
                body.extend_from_slice(&[(5 << 16) | 129, 3, add_id, mul_id, c]);
                vgpr[(vdst as usize) & 0xF] = add_id;
            }
            _ => {}
        }
    }

    body.extend_from_slice(&[(3 << 16) | 62, 23, vgpr[0]]);

    let mut spv = vec![
        SPIRV_MAGIC, SPIRV_VERSION_1_3, 0x0001_0000, next_id.get(), 0,
        (2 << 16) | 17, 1,
        (3 << 16) | 14, 0, 1,
        (6 << 16) | 15, 5, 4, u32::from_le_bytes(*b"main"), 0, 11,
        (6 << 16) | 16, 4, 17, 64, 1, 1,
        (4 << 16) | 71, 11, 11, 28,
        (4 << 16) | 71, 13, 6, 4,
        (3 << 16) | 71, 14, 3,
        (5 << 16) | 72, 14, 0, 35, 0,
        (4 << 16) | 71, 17, 34, 0,
        (4 << 16) | 71, 17, 33, 1,
    ];
    spv.extend_from_slice(&decls);
    spv.extend_from_slice(&[(5 << 16) | 54, 1, 4, 0, 2, (2 << 16) | 248, 5]);
    spv.extend_from_slice(&body);
    spv.extend_from_slice(&[(1 << 16) | 253, (1 << 16) | 56]);
    spv
}
