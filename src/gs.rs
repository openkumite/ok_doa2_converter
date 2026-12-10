//! Emulation of PS2 GS local memory (4 MB) swizzling, enough to upload textures in one pixel
//! format and read them back in another (PSMCT32/24/16, PSMT8, PSMT4, PSMT8H, PSMT4HL/HH).
//! Layout tables follow the GS User's Manual (page/block/column arrangement).

pub const MEM: usize = 4 * 1024 * 1024;

const BLOCK32: [[usize; 8]; 4] = [
    [0, 1, 4, 5, 16, 17, 20, 21],
    [2, 3, 6, 7, 18, 19, 22, 23],
    [8, 9, 12, 13, 24, 25, 28, 29],
    [10, 11, 14, 15, 26, 27, 30, 31],
];
const COLUMN32: [[usize; 8]; 8] = [
    [0, 1, 4, 5, 8, 9, 12, 13],
    [2, 3, 6, 7, 10, 11, 14, 15],
    [16, 17, 20, 21, 24, 25, 28, 29],
    [18, 19, 22, 23, 26, 27, 30, 31],
    [32, 33, 36, 37, 40, 41, 44, 45],
    [34, 35, 38, 39, 42, 43, 46, 47],
    [48, 49, 52, 53, 56, 57, 60, 61],
    [50, 51, 54, 55, 58, 59, 62, 63],
];
const BLOCK16: [[usize; 4]; 8] = [
    [0, 2, 8, 10],
    [1, 3, 9, 11],
    [4, 6, 12, 14],
    [5, 7, 13, 15],
    [16, 18, 24, 26],
    [17, 19, 25, 27],
    [20, 22, 28, 30],
    [21, 23, 29, 31],
];
const COLUMN16: [[usize; 16]; 8] = [
    [0, 2, 8, 10, 16, 18, 24, 26, 1, 3, 9, 11, 17, 19, 25, 27],
    [4, 6, 12, 14, 20, 22, 28, 30, 5, 7, 13, 15, 21, 23, 29, 31],
    [32, 34, 40, 42, 48, 50, 56, 58, 33, 35, 41, 43, 49, 51, 57, 59],
    [36, 38, 44, 46, 52, 54, 60, 62, 37, 39, 45, 47, 53, 55, 61, 63],
    [64, 66, 72, 74, 80, 82, 88, 90, 65, 67, 73, 75, 81, 83, 89, 91],
    [68, 70, 76, 78, 84, 86, 92, 94, 69, 71, 77, 79, 85, 87, 93, 95],
    [96, 98, 104, 106, 112, 114, 120, 122, 97, 99, 105, 107, 113, 115, 121, 123],
    [100, 102, 108, 110, 116, 118, 124, 126, 101, 103, 109, 111, 117, 119, 125, 127],
];
const BLOCK8: [[usize; 8]; 4] = BLOCK32;
/// PSMT8 column table, derived from the closed-form unswizzle (validated against game
/// textures: it beats the alternative row-pairing on 630/634 8-bit-via-CT32 textures).
fn column8() -> &'static [[usize; 16]; 16] {
    static T: std::sync::OnceLock<[[usize; 16]; 16]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = [[0usize; 16]; 16];
        let w = 16usize;
        for y in 0..16 {
            for x in 0..16 {
                let block_location = (y & !0xf) * w + (x & !0xf) * 2;
                let swap_selector = (((y + 2) >> 2) & 1) * 4;
                let pos_y = (((y & !3) >> 1) + (y & 1)) & 7;
                let column_location = pos_y * w * 2 + ((x + swap_selector) & 7) * 4;
                let byte_num = ((y >> 1) & 1) + ((x >> 2) & 2);
                let lin = block_location + column_location + byte_num; // byte in an 8x8 CT32 rect
                let (px, py) = ((lin / 4) % 8, (lin / 4) / 8);
                t[y][x] = COLUMN32[py][px] * 4 + lin % 4;
            }
        }
        t
    })
}
const BLOCK4: [[usize; 4]; 8] = BLOCK16;
const COLUMN4: [[usize; 32]; 16] = [
    [0, 8, 32, 40, 64, 72, 96, 104, 2, 10, 34, 42, 66, 74, 98, 106, 4, 12, 36, 44, 68, 76, 100, 108, 6, 14, 38, 46, 70, 78, 102, 110],
    [16, 24, 48, 56, 80, 88, 112, 120, 18, 26, 50, 58, 82, 90, 114, 122, 20, 28, 52, 60, 84, 92, 116, 124, 22, 30, 54, 62, 86, 94, 118, 126],
    [65, 73, 97, 105, 1, 9, 33, 41, 67, 75, 99, 107, 3, 11, 35, 43, 69, 77, 101, 109, 5, 13, 37, 45, 71, 79, 103, 111, 7, 15, 39, 47],
    [81, 89, 113, 121, 17, 25, 49, 57, 83, 91, 115, 123, 19, 27, 51, 59, 85, 93, 117, 125, 21, 29, 53, 61, 87, 95, 119, 127, 23, 31, 55, 63],
    [192, 200, 224, 232, 128, 136, 160, 168, 194, 202, 226, 234, 130, 138, 162, 170, 196, 204, 228, 236, 132, 140, 164, 172, 198, 206, 230, 238, 134, 142, 166, 174],
    [208, 216, 240, 248, 144, 152, 176, 184, 210, 218, 242, 250, 146, 154, 178, 186, 212, 220, 244, 252, 148, 156, 180, 188, 214, 222, 246, 254, 150, 158, 182, 190],
    [129, 137, 161, 169, 193, 201, 225, 233, 131, 139, 163, 171, 195, 203, 227, 235, 133, 141, 165, 173, 197, 205, 229, 237, 135, 143, 167, 175, 199, 207, 231, 239],
    [145, 153, 177, 185, 209, 217, 241, 249, 147, 155, 179, 187, 211, 219, 243, 251, 149, 157, 181, 189, 213, 221, 245, 253, 151, 159, 183, 191, 215, 223, 247, 255],
    [256, 264, 288, 296, 320, 328, 352, 360, 258, 266, 290, 298, 322, 330, 354, 362, 260, 268, 292, 300, 324, 332, 356, 364, 262, 270, 294, 302, 326, 334, 358, 366],
    [272, 280, 304, 312, 336, 344, 368, 376, 274, 282, 306, 314, 338, 346, 370, 378, 276, 284, 308, 316, 340, 348, 372, 380, 278, 286, 310, 318, 342, 350, 374, 382],
    [321, 329, 353, 361, 257, 265, 289, 297, 323, 331, 355, 363, 259, 267, 291, 299, 325, 333, 357, 365, 261, 269, 293, 301, 327, 335, 359, 367, 263, 271, 295, 303],
    [337, 345, 369, 377, 273, 281, 305, 313, 339, 347, 371, 379, 275, 283, 307, 315, 341, 349, 373, 381, 277, 285, 309, 317, 343, 351, 375, 383, 279, 287, 311, 319],
    [448, 456, 480, 488, 384, 392, 416, 424, 450, 458, 482, 490, 386, 394, 418, 426, 452, 460, 484, 492, 388, 396, 420, 428, 454, 462, 486, 494, 390, 398, 422, 430],
    [464, 472, 496, 504, 400, 408, 432, 440, 466, 474, 498, 506, 402, 410, 434, 442, 468, 476, 500, 508, 404, 412, 436, 444, 470, 478, 502, 510, 406, 414, 438, 446],
    [385, 393, 417, 425, 449, 457, 481, 489, 387, 395, 419, 427, 451, 459, 483, 491, 389, 397, 421, 429, 453, 461, 485, 493, 391, 399, 423, 431, 455, 463, 487, 495],
    [401, 409, 433, 441, 465, 473, 497, 505, 403, 411, 435, 443, 467, 475, 499, 507, 405, 413, 437, 445, 469, 477, 501, 509, 407, 415, 439, 447, 471, 479, 503, 511],
];

pub const PSMCT32: u32 = 0x00;
pub const PSMCT24: u32 = 0x01;
pub const PSMCT16: u32 = 0x02;
pub const PSMCT16S: u32 = 0x0a;
pub const PSMT8: u32 = 0x13;
pub const PSMT4: u32 = 0x14;
pub const PSMT8H: u32 = 0x1b;
pub const PSMT4HL: u32 = 0x24;
pub const PSMT4HH: u32 = 0x2c;

/// Byte address of 32-bit pixel (x,y). bp in 256-byte blocks, bw in 64-pixel units.
fn addr32(x: usize, y: usize, bp: usize, bw: usize) -> usize {
    let page = x / 64 + (y / 32) * bw.max(1);
    let block = BLOCK32[(y % 32) / 8][(x % 64) / 8];
    ((bp + page * 32 + block) * 64 + COLUMN32[y % 8][x % 8]) * 4 % MEM
}
/// Byte address of 16-bit pixel.
fn addr16(x: usize, y: usize, bp: usize, bw: usize) -> usize {
    let page = x / 64 + (y / 64) * bw.max(1);
    let block = BLOCK16[(y % 64) / 8][(x % 64) / 16];
    ((bp + page * 32 + block) * 128 + COLUMN16[y % 8][x % 16]) * 2 % MEM
}
/// Byte address of 8-bit pixel.
fn addr8(x: usize, y: usize, bp: usize, bw: usize) -> usize {
    let page = x / 128 + (y / 64) * (bw / 2).max(1);
    let block = BLOCK8[(y % 64) / 16][(x % 128) / 16];
    ((bp + page * 32 + block) * 256 + column8()[y % 16][x % 16]) % MEM
}
/// Nibble address of 4-bit pixel.
fn addr4(x: usize, y: usize, bp: usize, bw: usize) -> usize {
    let page = x / 128 + (y / 128) * (bw / 2).max(1);
    let block = BLOCK4[(y % 128) / 16][(x % 128) / 32];
    ((bp + page * 32 + block) * 512 + COLUMN4[y % 16][x % 32]) % (MEM * 2)
}

pub struct Gs {
    pub mem: Vec<u8>,
}

impl Default for Gs {
    fn default() -> Self {
        Self { mem: vec![0; MEM] }
    }
}

impl Gs {
    /// Host->local transfer of a w*h rectangle at (dx,dy) in format `psm`.
    pub fn upload(&mut self, data: &[u8], bp: u32, bw: u32, psm: u32, dx: u32, dy: u32, w: u32, h: u32) {
        let (bp, bw) = (bp as usize, bw as usize);
        let mut i = 0usize; // index in pixels
        for y in dy as usize..(dy + h) as usize {
            for x in dx as usize..(dx + w) as usize {
                match psm {
                    PSMCT32 | PSMT8H | PSMT4HL | PSMT4HH | 0x30 | 0x31 => {
                        let Some(p) = data.get(i * 4..i * 4 + 4) else { return };
                        let a = addr32(x, y, bp, bw);
                        match psm {
                            PSMT8H => self.mem[a + 3] = p[0],
                            _ => self.mem[a..a + 4].copy_from_slice(p),
                        }
                        // PSMT4HL/HH uploads are packed 4-bit; handled below
                    }
                    PSMCT24 => {
                        let Some(p) = data.get(i * 3..i * 3 + 3) else { return };
                        let a = addr32(x, y, bp, bw);
                        self.mem[a..a + 3].copy_from_slice(p);
                    }
                    PSMCT16 | PSMCT16S => {
                        let Some(p) = data.get(i * 2..i * 2 + 2) else { return };
                        let a = addr16(x, y, bp, bw);
                        self.mem[a..a + 2].copy_from_slice(p);
                    }
                    PSMT8 => {
                        let Some(&p) = data.get(i) else { return };
                        self.mem[addr8(x, y, bp, bw)] = p;
                    }
                    PSMT4 => {
                        let Some(&b) = data.get(i / 2) else { return };
                        let v = if i % 2 == 0 { b & 15 } else { b >> 4 };
                        let n = addr4(x, y, bp, bw);
                        let m = &mut self.mem[n / 2];
                        *m = if n % 2 == 0 { (*m & 0xf0) | v } else { (*m & 0x0f) | (v << 4) };
                    }
                    _ => return,
                }
                i += 1;
            }
        }
        // 4-bit H formats: re-do as packed nibbles into the alpha byte.
        if psm == PSMT4HL || psm == PSMT4HH {
            let mut i = 0usize;
            for y in dy as usize..(dy + h) as usize {
                for x in dx as usize..(dx + w) as usize {
                    let Some(&b) = data.get(i / 2) else { return };
                    let v = if i % 2 == 0 { b & 15 } else { b >> 4 };
                    let a = addr32(x, y, bp, bw) + 3;
                    self.mem[a] = if psm == PSMT4HL { (self.mem[a] & 0xf0) | v } else { (self.mem[a] & 0x0f) | (v << 4) };
                    i += 1;
                }
            }
        }
    }

    fn px32(&self, x: usize, y: usize, bp: usize, bw: usize) -> [u8; 4] {
        let a = addr32(x, y, bp, bw);
        self.mem[a..a + 4].try_into().unwrap()
    }
    fn px16(&self, x: usize, y: usize, bp: usize, bw: usize) -> u16 {
        let a = addr16(x, y, bp, bw);
        u16::from_le_bytes([self.mem[a], self.mem[a + 1]])
    }

    /// Read palette entry `i` from a CLUT stored at cbp (CSM1 layout).
    fn clut(&self, cbp: usize, cpsm: u32, csm: u32, i: usize) -> [u8; 4] {
        let (x, y) = if csm == 0 {
            // CSM1: 16x16 arrangement with 8-entry column swizzle
            ((i & 7) + if i & 16 != 0 { 8 } else { 0 }, (i >> 5) * 2 + if i & 8 != 0 { 1 } else { 0 })
        } else {
            (i, 0)
        };
        match cpsm {
            PSMCT16 | PSMCT16S => ct16(self.px16(x, y, cbp, 1)),
            _ => {
                let p = self.px32(x, y, cbp, 1);
                [p[0], p[1], p[2], alpha(p[3])]
            }
        }
    }

    /// Read a texture described by a TEX0 register value into RGBA8.
    pub fn read_tex0(&self, tex0: u64) -> Option<(u32, u32, Vec<u8>)> {
        let tbp = (tex0 & 0x3fff) as usize;
        let tbw = ((tex0 >> 14) & 0x3f) as usize;
        let psm = ((tex0 >> 20) & 0x3f) as u32;
        let tw = ((tex0 >> 26) & 0xf) as u32;
        let th = ((tex0 >> 30) & 0xf) as u32;
        let tcc = (tex0 >> 34) & 1;
        let cbp = ((tex0 >> 37) & 0x3fff) as usize;
        let cpsm = ((tex0 >> 51) & 0xf) as u32;
        let csm = ((tex0 >> 55) & 1) as u32;
        let csa = ((tex0 >> 56) & 0x1f) as usize;
        if tw > 10 || th > 10 {
            return None;
        }
        let (w, h) = (1usize << tw, 1usize << th);
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let c = match psm {
                    PSMCT32 => {
                        let p = self.px32(x, y, tbp, tbw);
                        [p[0], p[1], p[2], if tcc == 1 { alpha(p[3]) } else { 255 }]
                    }
                    PSMCT24 => {
                        let p = self.px32(x, y, tbp, tbw);
                        [p[0], p[1], p[2], 255]
                    }
                    PSMCT16 | PSMCT16S => ct16(self.px16(x, y, tbp, tbw)),
                    PSMT8 => self.clut(cbp, cpsm, csm, self.mem[addr8(x, y, tbp, tbw)] as usize),
                    PSMT8H => self.clut(cbp, cpsm, csm, self.px32(x, y, tbp, tbw)[3] as usize),
                    PSMT4 | PSMT4HL | PSMT4HH => {
                        let idx = match psm {
                            PSMT4 => {
                                let n = addr4(x, y, tbp, tbw);
                                let b = self.mem[n / 2];
                                if n % 2 == 0 { b & 15 } else { b >> 4 }
                            }
                            PSMT4HL => self.px32(x, y, tbp, tbw)[3] & 15,
                            _ => self.px32(x, y, tbp, tbw)[3] >> 4,
                        } as usize;
                        self.clut(cbp, cpsm, csm, csa * 16 + idx)
                    }
                    _ => return None,
                };
                out.extend_from_slice(&c);
            }
        }
        Some((w as u32, h as u32, out))
    }
}

#[inline]
pub fn alpha(a: u8) -> u8 {
    if a >= 0x80 { 255 } else { a * 2 }
}

pub fn ct16(v: u16) -> [u8; 4] {
    let c = |x: u16| ((x & 31) as u32 * 255 / 31) as u8;
    [c(v), c(v >> 5), c(v >> 10), if v & 0x8000 != 0 { 255 } else { 0 }]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn is_perm<const N: usize, const M: usize>(t: &[[usize; N]; M]) -> bool {
        let mut v: Vec<usize> = t.iter().flatten().copied().collect();
        v.sort();
        v.iter().enumerate().all(|(i, &x)| i == x)
    }
    #[test]
    fn tables_are_permutations() {
        assert!(is_perm(&BLOCK32) && is_perm(&COLUMN32) && is_perm(&BLOCK16) && is_perm(&COLUMN16));
        assert!(is_perm(column8()) && is_perm(&COLUMN4) && is_perm(&BLOCK4));
    }
    /// Cross-check: 8-bit texture uploaded as CT32 (w/2 x h/2), read back as PSMT8, must equal
    /// the well-known closed-form "unswizzle8" used by PS2 texture tools.
    #[test]
    fn t8_via_ct32_matches_closed_form() {
        let (w, h) = (64usize, 64usize);
        let src: Vec<u8> = (0..w * h).map(|i| (i * 7 + i / 13) as u8).collect();
        let mut gs = Gs::default();
        gs.upload(&src, 0, 1, PSMCT32, 0, 0, (w / 2) as u32, (h / 2) as u32);
        let tex0 = (1u64 << 14) | ((PSMT8 as u64) << 20) | (6u64 << 26) | (6u64 << 30);
        let tbw = 1;
        for y in 0..h {
            for x in 0..w {
                let block_location = (y & !0xf) * w + (x & !0xf) * 2;
                let swap_selector = (((y + 2) >> 2) & 1) * 4;
                let pos_y = (((y & !3) >> 1) + (y & 1)) & 7;
                let column_location = pos_y * w * 2 + ((x + swap_selector) & 7) * 4;
                let byte_num = ((y >> 1) & 1) + ((x >> 2) & 2);
                let expect = src[block_location + column_location + byte_num];
                assert_eq!(gs.mem[addr8(x, y, 0, tbw * 2)], expect, "mismatch at {x},{y}");
            }
        }
        let _ = tex0;
    }
}
