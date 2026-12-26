use crate::gpu::bc_decode::GnmTexFormat;
use crate::gpu::shader_recompiler::{compile_rdna2_to_spirv, ShaderStage};
use crate::hle::video_out;
use std::sync::Mutex;

const IT_NOP: u32 = 0x10;
const IT_DISPATCH_DIRECT: u32 = 0x15;
const IT_DISPATCH_INDIRECT: u32 = 0x16;
const IT_DRAW_INDIRECT: u32 = 0x24;
const IT_DRAW_INDEX_INDIRECT: u32 = 0x25;
const IT_SET_BASE: u32 = 0x79;
const IT_INDEX_TYPE: u32 = 0x2A;
const IT_DRAW_INDEX_2: u32 = 0x27;
const IT_DRAW_INDEX_AUTO: u32 = 0x2D;
const IT_WRITE_DATA: u32 = 0x37;
const IT_SET_CONTEXT_REG: u32 = 0x69;
const IT_SET_SH_REG: u32 = 0x76;
const IT_EVENT_WRITE: u32 = 0x46;

#[derive(Clone, Copy)]
pub struct BoundTexture {
    pub addr: usize,
    pub width: u32,
    pub height: u32,
    pub format: GnmTexFormat,
}

#[derive(Clone, Copy)]
pub struct IndexedDraw {
    pub index_count: u32,
    pub index_addr: usize,
    pub index_is_u32: bool,
}

#[derive(Clone, Copy)]
pub struct RenderTargetConfig {
    pub rtt_addr: usize,
    pub rtt_width: u32,
    pub rtt_height: u32,
}

struct GpuRegisterState {
    ps_addr: usize,
    vs_addr: usize,
    cs_addr: usize,
    vb_addr: usize,
    ib_addr: usize,
    indirect_base_addr: usize,
    cs_buf_addr: usize,
    cs_buf_bytes: usize,
    tex_addr: usize,
    tex_width: u32,
    tex_height: u32,
    tex_format: GnmTexFormat,
    rtt_addr: usize,
    rtt_width: u32,
    rtt_height: u32,
    alpha_blend: bool,
    index_is_u32: bool,
    mvp: [f32; 16],
}

static GPU_STATE: Mutex<GpuRegisterState> = Mutex::new(GpuRegisterState {
    ps_addr: 0,
    vs_addr: 0,
    cs_addr: 0,
    vb_addr: 0,
    ib_addr: 0,
    indirect_base_addr: 0,
    cs_buf_addr: 0,
    cs_buf_bytes: 0,
    tex_addr: 0,
    tex_width: 0,
    tex_height: 0,
    tex_format: GnmTexFormat::Rgba8,
    rtt_addr: 0,
    rtt_width: 0,
    rtt_height: 0,
    alpha_blend: false,
    index_is_u32: false,
    mvp: [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ],
});
pub fn process_pm4_command_buffer(dcb_ptr: *const u32, size_bytes: u32) {
    if dcb_ptr.is_null() || size_bytes < 4 {
        return;
    }

    let dword_count = (size_bytes as usize) / 4;
    let stream = unsafe { std::slice::from_raw_parts(dcb_ptr, dword_count) };
    let mut idx = 0;

    while idx < stream.len() {
        let header = stream[idx];
        let pkt_type = (header >> 30) & 0x3;

        if pkt_type != 3 {
            idx += 1;
            continue;
        }

        let count = ((header >> 16) & 0x3FFF) as usize;
        let opcode = (header >> 8) & 0xFF;
        let payload_start = idx + 1;
        let next_idx = payload_start + count + 1;

        if next_idx > stream.len() {
            break;
        }

        let payload = &stream[payload_start..next_idx];

        match opcode {
            IT_NOP | IT_EVENT_WRITE => {}
            IT_INDEX_TYPE => {
                if !payload.is_empty() {
                    if let Ok(mut st) = GPU_STATE.lock() {
                        st.index_is_u32 = (payload[0] & 0x1) != 0;
                    }
                }
            }
            IT_SET_CONTEXT_REG => {
                if payload.len() >= 2 {
                    let reg_offset = payload[0] & 0xFFFF;
                    if let Ok(mut st) = GPU_STATE.lock() {
                        match reg_offset {
                            0x1E0 => st.alpha_blend = (payload[1] & 0x1) != 0,
                            0x318 => {
                                if payload.len() >= 4 {
                                    st.rtt_addr = ((payload[2] as usize) << 32) | (payload[1] as usize);
                                    st.rtt_width = if st.rtt_addr != 0 { (payload[3] & 0x3FFF) + 1 } else { 0 };
                                    st.rtt_height = if st.rtt_addr != 0 { ((payload[3] >> 14) & 0x3FFF) + 1 } else { 0 };
                                } else {
                                    st.rtt_addr = 0;
                                    st.rtt_width = 0;
                                    st.rtt_height = 0;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            IT_SET_SH_REG => {
                if payload.len() >= 3 {
                    let reg_offset = payload[0] & 0xFFFF;
                    let addr = (((payload[2] as usize) & 0xFFFF) << 40) | ((payload[1] as usize) << 8);
                    if let Ok(mut st) = GPU_STATE.lock() {
                        match reg_offset {
                            0x08 => st.ps_addr = addr,
                            0x48 => st.vs_addr = addr,
                            0x20C => st.cs_addr = addr,
                            0x0C => {
                                st.tex_addr = addr;
                                if payload.len() >= 4 {
                                    st.tex_width = (payload[3] & 0x3FFF) + 1;
                                    st.tex_height = ((payload[3] >> 14) & 0x3FFF) + 1;
                                    st.tex_format = GnmTexFormat::from_raw((payload[3] >> 28) & 0xF);
                                }
                            }
                            0x210 => {
                                st.cs_buf_addr = ((payload[2] as usize) << 32) | (payload[1] as usize);
                                st.cs_buf_bytes = if payload.len() >= 4 { payload[3] as usize } else { 256 };
                            }
                            _ => {}
                        }
                    }
                }
            }
            IT_SET_BASE => {
                if payload.len() >= 3 {
                    let base_index = payload[0] & 0xF;
                    let addr = ((payload[2] as usize) << 32) | (payload[1] as usize);
                    if let Ok(mut st) = GPU_STATE.lock() {
                        match base_index {
                            1 => st.indirect_base_addr = addr,
                            2 => st.ib_addr = addr,
                            _ => st.vb_addr = addr,
                        }
                    }
                }
            }
            IT_WRITE_DATA => {
                if payload.len() >= 19 {
                    if let Ok(mut st) = GPU_STATE.lock() {
                        for i in 0..16 {
                            st.mvp[i] = f32::from_bits(payload[3 + i]);
                        }
                    }
                }
            }
            IT_DISPATCH_DIRECT => {
                if payload.len() >= 3 {
                    let dim_x = payload[0].max(1);
                    let dim_y = payload[1].max(1);
                    let dim_z = payload[2].max(1);
                    if let Ok(st) = GPU_STATE.lock() {
                        let cs_spv = compile_rdna2_to_spirv(ShaderStage::Compute, st.cs_addr as *const u32);
                        let byte_len = if st.cs_buf_bytes > 0 {
                            st.cs_buf_bytes
                        } else {
                            (dim_x * dim_y * dim_z * 64 * 4) as usize
                        };
                        video_out::submit_compute_dispatch(
                            &cs_spv,
                            dim_x,
                            dim_y,
                            dim_z,
                            st.cs_buf_addr as *mut u8,
                            byte_len,
                        );
                    }
                }
            }
            IT_DISPATCH_INDIRECT => {
                if let Ok(st) = GPU_STATE.lock() {
                    let offset = payload.first().copied().unwrap_or(0) as usize;
                    let args_ptr = (st.indirect_base_addr + offset) as *const u32;
                    if !args_ptr.is_null() {
                        let args = unsafe { std::slice::from_raw_parts(args_ptr, 3) };
                        let dim_x = args[0].max(1);
                        let dim_y = args[1].max(1);
                        let dim_z = args[2].max(1);
                        let cs_spv = compile_rdna2_to_spirv(ShaderStage::Compute, st.cs_addr as *const u32);
                        let byte_len = if st.cs_buf_bytes > 0 {
                            st.cs_buf_bytes
                        } else {
                            (dim_x * dim_y * dim_z * 64 * 4) as usize
                        };
                        video_out::submit_compute_dispatch(
                            &cs_spv,
                            dim_x,
                            dim_y,
                            dim_z,
                            st.cs_buf_addr as *mut u8,
                            byte_len,
                        );
                    }
                }
            }
            IT_DRAW_INDIRECT => {
                if let Ok(st) = GPU_STATE.lock() {
                    let offset = payload.first().copied().unwrap_or(0) as usize;
                    let args_ptr = (st.indirect_base_addr + offset) as *const u32;
                    if !args_ptr.is_null() {
                        let vertex_count = unsafe { *args_ptr };
                        let vs_spv = compile_rdna2_to_spirv(ShaderStage::Vertex, st.vs_addr as *const u32);
                        let ps_spv = compile_rdna2_to_spirv(ShaderStage::Fragment, st.ps_addr as *const u32);
                        let tex = BoundTexture {
                            addr: st.tex_addr,
                            width: st.tex_width,
                            height: st.tex_height,
                            format: st.tex_format,
                        };
                        let rtt = RenderTargetConfig {
                            rtt_addr: st.rtt_addr,
                            rtt_width: st.rtt_width,
                            rtt_height: st.rtt_height,
                        };
                        video_out::submit_3d_draw(
                            &vs_spv,
                            &ps_spv,
                            vertex_count,
                            st.vb_addr as *const f32,
                            &st.mvp,
                            tex,
                            None,
                            st.alpha_blend,
                            rtt,
                        );
                    }
                }
            }
            IT_DRAW_INDEX_INDIRECT => {
                if let Ok(st) = GPU_STATE.lock() {
                    let offset = payload.first().copied().unwrap_or(0) as usize;
                    let args_ptr = (st.indirect_base_addr + offset) as *const u32;
                    if !args_ptr.is_null() {
                        let index_count = unsafe { *args_ptr };
                        let vs_spv = compile_rdna2_to_spirv(ShaderStage::Vertex, st.vs_addr as *const u32);
                        let ps_spv = compile_rdna2_to_spirv(ShaderStage::Fragment, st.ps_addr as *const u32);
                        let tex = BoundTexture {
                            addr: st.tex_addr,
                            width: st.tex_width,
                            height: st.tex_height,
                            format: st.tex_format,
                        };
                        let indexed = Some(IndexedDraw {
                            index_count,
                            index_addr: st.ib_addr,
                            index_is_u32: st.index_is_u32,
                        });
                        let rtt = RenderTargetConfig {
                            rtt_addr: st.rtt_addr,
                            rtt_width: st.rtt_width,
                            rtt_height: st.rtt_height,
                        };
                        video_out::submit_3d_draw(
                            &vs_spv,
                            &ps_spv,
                            index_count,
                            st.vb_addr as *const f32,
                            &st.mvp,
                            tex,
                            indexed,
                            st.alpha_blend,
                            rtt,
                        );
                    }
                }
            }
            IT_DRAW_INDEX_2 => {
                if payload.len() >= 4 {
                    let index_addr = ((payload[2] as usize) << 32) | (payload[1] as usize);
                    let index_count = payload[3];
                    if let Ok(st) = GPU_STATE.lock() {
                        let vs_spv = compile_rdna2_to_spirv(ShaderStage::Vertex, st.vs_addr as *const u32);
                        let ps_spv = compile_rdna2_to_spirv(ShaderStage::Fragment, st.ps_addr as *const u32);
                        let tex = BoundTexture {
                            addr: st.tex_addr,
                            width: st.tex_width,
                            height: st.tex_height,
                            format: st.tex_format,
                        };
                        let indexed = Some(IndexedDraw {
                            index_count,
                            index_addr,
                            index_is_u32: st.index_is_u32,
                        });
                        let rtt = RenderTargetConfig {
                            rtt_addr: st.rtt_addr,
                            rtt_width: st.rtt_width,
                            rtt_height: st.rtt_height,
                        };
                        video_out::submit_3d_draw(
                            &vs_spv,
                            &ps_spv,
                            index_count,
                            st.vb_addr as *const f32,
                            &st.mvp,
                            tex,
                            indexed,
                            st.alpha_blend,
                            rtt,
                        );
                    }
                }
            }
            IT_DRAW_INDEX_AUTO => {
                let vertex_count = payload.first().copied().unwrap_or(0);
                if let Ok(st) = GPU_STATE.lock() {
                    let vs_spv = compile_rdna2_to_spirv(ShaderStage::Vertex, st.vs_addr as *const u32);
                    let ps_spv = compile_rdna2_to_spirv(ShaderStage::Fragment, st.ps_addr as *const u32);
                    let tex = BoundTexture {
                        addr: st.tex_addr,
                        width: st.tex_width,
                        height: st.tex_height,
                        format: st.tex_format,
                    };
                    let rtt = RenderTargetConfig {
                        rtt_addr: st.rtt_addr,
                        rtt_width: st.rtt_width,
                        rtt_height: st.rtt_height,
                    };
                    video_out::submit_3d_draw(
                        &vs_spv,
                        &ps_spv,
                        vertex_count,
                        st.vb_addr as *const f32,
                        &st.mvp,
                        tex,
                        None,
                        st.alpha_blend,
                        rtt,
                    );
                }
            }
            _ => {}
        }

        idx = next_idx;
    }
}

