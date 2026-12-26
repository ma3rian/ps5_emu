use crate::gpu::shader_recompiler::{compile_rdna2_to_spirv, ShaderStage};
use crate::hle::video_out;
use std::collections::HashMap;

const IT_NOP: u32 = 0x10;
const IT_DRAW_INDEX_2: u32 = 0x27;
const IT_DRAW_INDEX_AUTO: u32 = 0x2D;
const IT_WRITE_DATA: u32 = 0x37;
const IT_EVENT_WRITE_EOP: u32 = 0x47;
const IT_SET_CONTEXT_REG: u32 = 0x69;
const IT_SET_SH_REG: u32 = 0x76;
const IT_SET_BASE: u32 = 0x79;

const SPI_SHADER_PGM_LO_PS: u32 = 0x2C08;
const SPI_SHADER_PGM_HI_PS: u32 = 0x2C09;
const SPI_SHADER_USER_DATA_PS_0: u32 = 0x2C0C;
const SPI_SHADER_PGM_LO_VS: u32 = 0x2C48;
const SPI_SHADER_PGM_HI_VS: u32 = 0x2C49;

#[derive(Clone, Copy, Default)]
pub struct BoundTexture {
    pub addr: usize,
    pub width: u32,
    pub height: u32,
}

pub struct GpuContextState {
    pub sh_regs: HashMap<u32, u32>,
    pub ctx_regs: HashMap<u32, u32>,
    pub compiled_shaders: HashMap<usize, Vec<u32>>,
    pub vertex_buffer_addr: usize,
    pub bound_texture: BoundTexture,
    pub mvp_matrix: [f32; 16],
    pub draw_count: u64,
}

impl GpuContextState {
    pub fn new() -> Self {
        let identity: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            0.0, 0.0, 0.0, 1.0,
        ];
        Self {
            sh_regs: HashMap::new(),
            ctx_regs: HashMap::new(),
            compiled_shaders: HashMap::new(),
            vertex_buffer_addr: 0,
            bound_texture: BoundTexture::default(),
            mvp_matrix: identity,
            draw_count: 0,
        }
    }

    fn get_shader_addr(&self, lo_reg: u32, hi_reg: u32) -> usize {
        let lo = *self.sh_regs.get(&lo_reg).unwrap_or(&0) as usize;
        let hi = *self.sh_regs.get(&hi_reg).unwrap_or(&0) as usize;
        ((hi << 32) | lo) << 8
    }

    fn refresh_ps_texture_descriptor(&mut self) {
        // PS5 GCN/RDNA2 8-dword T# descriptor in SPI_SHADER_USER_DATA_PS_0..7:
        // dword[0] = base_addr_lo (256B aligned), dword[1] = base_addr_hi (16 bits),
        // dword[2] = (width - 1) | ((height - 1) << 14)
        let t0 = *self.sh_regs.get(&SPI_SHADER_USER_DATA_PS_0).unwrap_or(&0) as usize;
        let t1 = *self.sh_regs.get(&(SPI_SHADER_USER_DATA_PS_0 + 1)).unwrap_or(&0) as usize;
        let t2 = *self.sh_regs.get(&(SPI_SHADER_USER_DATA_PS_0 + 2)).unwrap_or(&0);
        if t0 != 0 && t2 != 0 {
            let addr = (((t1 & 0xFFFF) << 32) | t0) << 8;
            let width = (t2 & 0x3FFF) + 1;
            let height = ((t2 >> 14) & 0x3FFF) + 1;
            self.bound_texture = BoundTexture { addr, width, height };
        }
    }

    fn get_or_compile_shaders(&mut self) -> Option<(Vec<u32>, Vec<u32>)> {
        let vs_addr = self.get_shader_addr(SPI_SHADER_PGM_LO_VS, SPI_SHADER_PGM_HI_VS);
        let ps_addr = self.get_shader_addr(SPI_SHADER_PGM_LO_PS, SPI_SHADER_PGM_HI_PS);
        if vs_addr == 0 || ps_addr == 0 {
            return None;
        }

        if !self.compiled_shaders.contains_key(&vs_addr) {
            let spv = compile_rdna2_to_spirv(ShaderStage::Vertex, vs_addr as *const u32);
            self.compiled_shaders.insert(vs_addr, spv);
        }
        if !self.compiled_shaders.contains_key(&ps_addr) {
            let spv = compile_rdna2_to_spirv(ShaderStage::Fragment, ps_addr as *const u32);
            self.compiled_shaders.insert(ps_addr, spv);
        }

        Some((
            self.compiled_shaders[&vs_addr].clone(),
            self.compiled_shaders[&ps_addr].clone(),
        ))
    }

    pub fn process_command_buffer(&mut self, cmd_ptr: *const u32, size_in_bytes: u32) {
        if cmd_ptr.is_null() || size_in_bytes < 4 {
            return;
        }

        let dword_count = (size_in_bytes / 4) as usize;
        let dwords = unsafe { std::slice::from_raw_parts(cmd_ptr, dword_count) };
        let mut idx = 0;

        while idx < dwords.len() {
            let header = dwords[idx];
            let pkt_type = (header >> 30) & 0x3;

            if pkt_type != 3 {
                idx += 1;
                continue;
            }

            let count = ((header >> 16) & 0x3FFF) as usize;
            let opcode = (header >> 8) & 0xFF;
            let body_start = idx + 1;
            let body_end = (body_start + count + 1).min(dwords.len());
            let body = &dwords[body_start..body_end];

            match opcode {
                IT_NOP => {}
                IT_SET_SH_REG => {
                    if !body.is_empty() {
                        let base_reg = 0x2C00 + (body[0] & 0xFFFF);
                        for (i, &val) in body[1..].iter().enumerate() {
                            self.sh_regs.insert(base_reg + i as u32, val);
                        }
                        self.refresh_ps_texture_descriptor();
                    }
                }
                IT_SET_CONTEXT_REG => {
                    if !body.is_empty() {
                        let base_reg = 0xA000 + (body[0] & 0xFFFF);
                        for (i, &val) in body[1..].iter().enumerate() {
                            self.ctx_regs.insert(base_reg + i as u32, val);
                        }
                    }
                }
                IT_SET_BASE => {
                    if body.len() >= 3 {
                        let lo = body[1] as usize;
                        let hi = body[2] as usize;
                        self.vertex_buffer_addr = (hi << 32) | lo;
                    }
                }
                IT_WRITE_DATA => {
                    if body.len() >= 19 {
                        for i in 0..16 {
                            self.mvp_matrix[i] = f32::from_bits(body[3 + i]);
                        }
                    }
                }
                IT_DRAW_INDEX_AUTO => {
                    let vertex_count = body.first().copied().unwrap_or(0);
                    self.draw_count += 1;
                    if let Some((vs_spv, ps_spv)) = self.get_or_compile_shaders() {
                        video_out::submit_3d_draw(
                            &vs_spv,
                            &ps_spv,
                            vertex_count,
                            self.vertex_buffer_addr as *const f32,
                            &self.mvp_matrix,
                            self.bound_texture,
                        );
                    }
                }
                IT_DRAW_INDEX_2 => {
                    let index_count = body.get(3).copied().unwrap_or(0);
                    self.draw_count += 1;
                    if let Some((vs_spv, ps_spv)) = self.get_or_compile_shaders() {
                        video_out::submit_3d_draw(
                            &vs_spv,
                            &ps_spv,
                            index_count,
                            self.vertex_buffer_addr as *const f32,
                            &self.mvp_matrix,
                            self.bound_texture,
                        );
                    }
                }
                IT_EVENT_WRITE_EOP => {
                    if body.len() >= 5 {
                        let addr_lo = body[1] as usize;
                        let addr_hi = (body[2] & 0xFFFF) as usize;
                        let dst_addr = (addr_hi << 32) | addr_lo;
                        let data_lo = body[3] as u64;
                        let data_hi = body[4] as u64;
                        let val = (data_hi << 32) | data_lo;
                        if dst_addr >= 0x8_0000_0000 {
                            unsafe {
                                *(dst_addr as *mut u64) = val;
                            }
                        }
                    }
                }
                _ => {}
            }

            idx = body_end;
        }
    }
}
