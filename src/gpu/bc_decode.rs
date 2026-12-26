#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GnmTexFormat {
    Rgba8 = 0,
    Bc1 = 1,
    Bc3 = 2,
    Bc4 = 3,
    Bc5 = 4,
    Bc7 = 5,
}

impl GnmTexFormat {
    pub fn from_raw(code: u32) -> Self {
        match code {
            1 => Self::Bc1,
            2 => Self::Bc3,
            3 => Self::Bc4,
            4 => Self::Bc5,
            5 => Self::Bc7,
            _ => Self::Rgba8,
        }
    }
}

fn rgb565_to_rgba8(c: u16) -> [u8; 4] {
    let r5 = ((c >> 11) & 0x1F) as u8;
    let g6 = ((c >> 5) & 0x3F) as u8;
    let b5 = (c & 0x1F) as u8;
    [
        (r5 << 3) | (r5 >> 2),
        (g6 << 2) | (g6 >> 4),
        (b5 << 3) | (b5 >> 2),
        255,
    ]
}

fn decode_bc1_block(src: &[u8]) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([src[0], src[1]]);
    let c1 = u16::from_le_bytes([src[2], src[3]]);
    let bits = u32::from_le_bytes([src[4], src[5], src[6], src[7]]);

    let mut pal = [[0u8; 4]; 4];
    pal[0] = rgb565_to_rgba8(c0);
    pal[1] = rgb565_to_rgba8(c1);

    if c0 > c1 {
        for ch in 0..3 {
            pal[2][ch] = ((2 * pal[0][ch] as u16 + pal[1][ch] as u16) / 3) as u8;
            pal[3][ch] = ((pal[0][ch] as u16 + 2 * pal[1][ch] as u16) / 3) as u8;
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for ch in 0..3 {
            pal[2][ch] = ((pal[0][ch] as u16 + pal[1][ch] as u16) / 2) as u8;
        }
        pal[2][3] = 255;
        pal[3] = [0, 0, 0, 0];
    }

    let mut out = [[0u8; 4]; 16];
    for i in 0..16 {
        let idx = ((bits >> (i * 2)) & 0x3) as usize;
        out[i] = pal[idx];
    }
    out
}

fn decode_bc4_channel(src: &[u8]) -> [u8; 16] {
    let a0 = src[0];
    let a1 = src[1];
    let mut pal = [0u8; 8];
    pal[0] = a0;
    pal[1] = a1;
    if a0 > a1 {
        for i in 1..=6 {
            pal[i + 1] = (((7 - i) as u16 * a0 as u16 + i as u16 * a1 as u16) / 7) as u8;
        }
    } else {
        for i in 1..=4 {
            pal[i + 1] = (((5 - i) as u16 * a0 as u16 + i as u16 * a1 as u16) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }

    let mut mask: u64 = 0;
    for b in 0..6 {
        mask |= (src[2 + b] as u64) << (b * 8);
    }
    let mut out = [0u8; 16];
    for i in 0..16 {
        let idx = ((mask >> (i * 3)) & 0x7) as usize;
        out[i] = pal[idx];
    }
    out
}

fn decode_bc7_block(src: &[u8]) -> [[u8; 4]; 16] {
    let lo = u64::from_le_bytes([src[0], src[1], src[2], src[3], src[4], src[5], src[6], src[7]]);
    let hi = u64::from_le_bytes([src[8], src[9], src[10], src[11], src[12], src[13], src[14], src[15]]);
    let mode = (lo.trailing_zeros()).min(7);
    let r0 = (((lo >> (mode + 8)) & 0x7F) as u8) << 1;
    let r1 = (((lo >> (mode + 15)) & 0x7F) as u8) << 1;
    let g0 = (((lo >> (mode + 22)) & 0x7F) as u8) << 1;
    let g1 = (((lo >> (mode + 29)) & 0x7F) as u8) << 1;
    let b0 = (((lo >> (mode + 36)) & 0x7F) as u8) << 1;
    let b1 = (((lo >> (mode + 43)) & 0x7F) as u8) << 1;

    let mut out = [[0u8; 4]; 16];
    for i in 0..16 {
        let w = ((hi >> (i * 4)) & 0xF) as u16;
        let inv = 15 - w;
        out[i] = [
            ((r0 as u16 * inv + r1 as u16 * w) / 15) as u8,
            ((g0 as u16 * inv + g1 as u16 * w) / 15) as u8,
            ((b0 as u16 * inv + b1 as u16 * w) / 15) as u8,
            255,
        ];
    }
    out
}

pub unsafe fn decode_texture_to_rgba8(addr: usize, width: u32, height: u32, fmt: GnmTexFormat) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut rgba = vec![0u8; w * h * 4];
    if addr == 0 || w == 0 || h == 0 {
        return rgba;
    }
    if fmt == GnmTexFormat::Rgba8 {
        let raw = std::slice::from_raw_parts(addr as *const u8, w * h * 4);
        rgba.copy_from_slice(raw);
        return rgba;
    }

    let bw = w.div_ceil(4);
    let bh = h.div_ceil(4);
    let block_bytes = match fmt {
        GnmTexFormat::Bc1 | GnmTexFormat::Bc4 => 8,
        GnmTexFormat::Bc3 | GnmTexFormat::Bc5 | GnmTexFormat::Bc7 => 16,
        GnmTexFormat::Rgba8 => 4,
    };
    let src = std::slice::from_raw_parts(addr as *const u8, bw * bh * block_bytes);

    for by in 0..bh {
        for bx in 0..bw {
            let b_idx = (by * bw + bx) * block_bytes;
            let block = &src[b_idx..b_idx + block_bytes];
            let pixels: [[u8; 4]; 16] = match fmt {
                GnmTexFormat::Bc1 => decode_bc1_block(block),
                GnmTexFormat::Bc3 => {
                    let alphas = decode_bc4_channel(&block[0..8]);
                    let mut rgb = decode_bc1_block(&block[8..16]);
                    for i in 0..16 { rgb[i][3] = alphas[i]; }
                    rgb
                }
                GnmTexFormat::Bc4 => {
                    let r = decode_bc4_channel(block);
                    let mut p = [[0u8; 4]; 16];
                    for i in 0..16 { p[i] = [r[i], r[i], r[i], 255]; }
                    p
                }
                GnmTexFormat::Bc5 => {
                    let r = decode_bc4_channel(&block[0..8]);
                    let g = decode_bc4_channel(&block[8..16]);
                    let mut p = [[0u8; 4]; 16];
                    for i in 0..16 { p[i] = [r[i], g[i], 128, 255]; }
                    p
                }
                GnmTexFormat::Bc7 => decode_bc7_block(block),
                GnmTexFormat::Rgba8 => unreachable!(),
            };

            for py in 0..4 {
                let dy = by * 4 + py;
                if dy >= h { continue; }
                for px in 0..4 {
                    let dx = bx * 4 + px;
                    if dx >= w { continue; }
                    let dst_off = (dy * w + dx) * 4;
                    rgba[dst_off..dst_off + 4].copy_from_slice(&pixels[py * 4 + px]);
                }
            }
        }
    }
    rgba
}
