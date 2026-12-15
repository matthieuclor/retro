use super::{
    combiner::Rgba,
    framebuffer::Memory,
    tile::{COLOR_INDEX, INTENSITY_ALPHA, Image, RGBA, Tile, YUV},
};

const WORDS: usize = 0x800;
const UPPER: usize = 0x400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    Tile,
    Block,
    Tlut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Copied {
    pub shorts: [u32; 8],
    pub upper: [bool; 6],
    pub nibbles: [u32; 6],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tmem {
    words: Vec<u16>,
}

impl Default for Tmem {
    fn default() -> Self {
        Self {
            words: vec![0; WORDS],
        }
    }
}

fn replicate(value: u32) -> i32 {
    ((value << 3) | ((value >> 2) & 7)) as i32
}

pub fn rgba16(color: u32) -> Rgba {
    [
        replicate(color >> 11),
        replicate((color >> 6) & 0x1F),
        replicate((color >> 1) & 0x1F),
        if color & 1 != 0 { 0xFF } else { 0 },
    ]
}

fn ia16(color: u32) -> Rgba {
    let intensity = (color >> 8) as i32;
    [intensity, intensity, intensity, (color & 0xFF) as i32]
}

fn pair(color: u32) -> Rgba {
    let (high, low) = ((color >> 8) as i32, (color & 0xFF) as i32);
    [high, low, high, low]
}

fn base(tile: &Tile, t: i32) -> u32 {
    tile.line
        .wrapping_mul((t & 0xFF) as u32)
        .wrapping_add(tile.address)
}

fn byte_swap(t: i32) -> u32 {
    if t & 1 != 0 { 4 } else { 0 }
}

fn word_swap(t: i32) -> u32 {
    if t & 1 != 0 { 2 } else { 0 }
}

#[inline(always)]
fn decoded(positions: [(i32, i32); 4], decode: impl Fn(i32, i32) -> Rgba) -> [Rgba; 4] {
    positions.map(|(s, t)| decode(s, t))
}

fn byte_address(tile: &Tile, s: i32, t: i32) -> u32 {
    (base(tile, t) << 3).wrapping_add(s as u32) ^ byte_swap(t)
}

fn nibble_address(tile: &Tile, s: i32, t: i32) -> u32 {
    ((base(tile, t) << 4).wrapping_add(s as u32) >> 1) ^ byte_swap(t)
}

fn word_address(tile: &Tile, s: i32, t: i32) -> u32 {
    (base(tile, t) << 2).wrapping_add(s as u32) ^ word_swap(t)
}

pub fn color_index(tile: &Tile, short: u32, nibble: u32) -> u32 {
    let (low_shift, high) = if tile.size == 0 {
        ((nibble ^ 3) << 2, tile.palette)
    } else {
        let shift = ((nibble & 2) ^ 2) << 2;
        let high = if shift != 0 { short >> 12 } else { short >> 4 };
        (shift, high & 0xF)
    };
    (high << 4) | ((short >> low_shift) & 0xF)
}

impl Tmem {
    pub(crate) fn bytes(&self) -> Vec<u8> {
        self.words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect()
    }

    pub(crate) fn restore(&mut self, bytes: &[u8]) {
        for (word, pair) in self.words.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *word = u16::from_le_bytes(*pair);
        }
    }

    fn word(&self, index: u32) -> u32 {
        u32::from(self.words[index as usize & (WORDS - 1)])
    }

    fn byte(&self, address: u32) -> u32 {
        let word = self.word(address >> 1);
        if address & 1 == 0 {
            word >> 8
        } else {
            word & 0xFF
        }
    }

    fn nibble(&self, address: u32, s: i32) -> u32 {
        let byte = self.byte(address);
        if s & 1 != 0 { byte & 0xF } else { byte >> 4 }
    }

    pub fn quad(&self, tile: &Tile, s: [i32; 2], t: [i32; 2]) -> [Rgba; 4] {
        let positions = [(s[0], t[0]), (s[1], t[0]), (s[0], t[1]), (s[1], t[1])];
        match (tile.format, tile.size) {
            (RGBA | 4, 0) => decoded(positions, |s, t| self.intensity4(tile, s, t)),
            (RGBA | COLOR_INDEX | 4, 1) => decoded(positions, |s, t| self.intensity8(tile, s, t)),
            (RGBA, 2) => decoded(positions, |s, t| self.rgba16(tile, s, t)),
            (RGBA, 3) => decoded(positions, |s, t| self.rgba32(tile, s, t)),
            (COLOR_INDEX, 0) => decoded(positions, |s, t| self.color_index4(tile, s, t)),
            (INTENSITY_ALPHA, 0) => decoded(positions, |s, t| self.intensity_alpha4(tile, s, t)),
            (INTENSITY_ALPHA, 1) => decoded(positions, |s, t| self.intensity_alpha8(tile, s, t)),
            (INTENSITY_ALPHA, 2) => decoded(positions, |s, t| self.intensity_alpha16(tile, s, t)),
            _ => decoded(positions, |s, t| self.pair(tile, s, t)),
        }
    }

    pub fn texel(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        self.texel_with_chroma(tile, s, t, 0)
    }

    #[inline(always)]
    pub fn texel_with_chroma(&self, tile: &Tile, s: i32, t: i32, chroma: i32) -> Rgba {
        match (tile.format, tile.size) {
            (RGBA | 4, 0) => self.intensity4(tile, s, t),
            (RGBA | COLOR_INDEX | 4, 1) => self.intensity8(tile, s, t),
            (RGBA, 2) => self.rgba16(tile, s, t),
            (RGBA, 3) => self.rgba32(tile, s, t),
            (YUV, 0 | 1) => {
                let mut value = self.byte(byte_address(tile, s, t) & 0x7FF) as i32;
                if tile.size == 0 {
                    value = (value & 0xF0) | (value >> 4);
                }
                [value - 0x80, value - 0x80, value, value]
            }
            (YUV, _) => {
                let raw = (base(tile, t) << 3).wrapping_add(s as u32);
                let shifted = raw.wrapping_add(chroma as u32);
                let chroma = self.word(((shifted >> 1) ^ word_swap(t)) & 0x3FF);
                let (u, v) = ((chroma >> 8) as i32 - 0x80, (chroma & 0xFF) as i32 - 0x80);
                let luma = ((raw ^ byte_swap(t)) & 0x7FF) | 0x800;
                if tile.size == 2 || s & 1 != 0 {
                    let y = self.byte(luma) as i32;
                    [u, v, y, y]
                } else {
                    let y = self.word(((raw >> 1) ^ word_swap(t)) & 0x3FF | UPPER as u32);
                    let high = (y >> 8) as i32;
                    [u, v, high, (high & 0xF) | (y & 0xF0) as i32]
                }
            }
            (COLOR_INDEX, 0) => self.color_index4(tile, s, t),
            (INTENSITY_ALPHA, 0) => self.intensity_alpha4(tile, s, t),
            (INTENSITY_ALPHA, 1) => self.intensity_alpha8(tile, s, t),
            (INTENSITY_ALPHA, 2) => self.intensity_alpha16(tile, s, t),
            _ => self.pair(tile, s, t),
        }
    }

    #[inline(always)]
    fn intensity4(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        let value = self.nibble(nibble_address(tile, s, t) & 0xFFF, s) as i32;
        [value * 0x11; 4]
    }

    #[inline(always)]
    fn intensity8(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        [self.byte(byte_address(tile, s, t) & 0xFFF) as i32; 4]
    }

    #[inline(always)]
    fn rgba16(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        rgba16(self.word(word_address(tile, s, t) & 0x7FF))
    }

    #[inline(always)]
    fn rgba32(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        let index = word_address(tile, s, t) & 0x3FF;
        let (high, low) = (self.word(index), self.word(index | UPPER as u32));
        [
            (high >> 8) as i32,
            (high & 0xFF) as i32,
            (low >> 8) as i32,
            (low & 0xFF) as i32,
        ]
    }

    #[inline(always)]
    fn color_index4(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        let value = self.nibble(nibble_address(tile, s, t) & 0xFFF, s);
        [((tile.palette << 4) as u8 as u32 | value) as i32; 4]
    }

    #[inline(always)]
    fn intensity_alpha4(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        let value = self.nibble(nibble_address(tile, s, t) & 0xFFF, s);
        let intensity = value & 0xE;
        let intensity = ((intensity << 4) | (intensity << 1) | (intensity >> 2)) as i32;
        [
            intensity,
            intensity,
            intensity,
            if value & 1 != 0 { 0xFF } else { 0 },
        ]
    }

    #[inline(always)]
    fn intensity_alpha8(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        let value = self.byte(byte_address(tile, s, t) & 0xFFF);
        let intensity = ((value & 0xF0) | (value >> 4)) as i32;
        let alpha = (value & 0xF) as i32 * 0x11;
        [intensity, intensity, intensity, alpha]
    }

    #[inline(always)]
    fn intensity_alpha16(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        ia16(self.word(word_address(tile, s, t) & 0x7FF))
    }

    #[inline(always)]
    fn pair(&self, tile: &Tile, s: i32, t: i32) -> Rgba {
        pair(self.word(word_address(tile, s, t) & 0x7FF))
    }

    pub fn palette_indices(&self, tile: &Tile, s: [i32; 2], t: [i32; 2]) -> [u32; 4] {
        let positions = [(s[0], t[0]), (s[1], t[0]), (s[0], t[1]), (s[1], t[1])];
        let byte = |s, t| self.byte(byte_address(tile, s, t) & 0x7FF);
        match (tile.format, tile.size) {
            (YUV, 0) => positions.map(|(s, t)| byte(s, t) >> 4),
            (YUV, _) | (_, 1) => positions.map(|(s, t)| byte(s, t)),
            (_, 0) => positions.map(|(s, t)| {
                (tile.palette << 4) | self.nibble(nibble_address(tile, s, t) & 0x7FF, s)
            }),
            _ => positions.map(|(s, t)| self.word(word_address(tile, s, t) & 0x3FF) >> 8),
        }
    }

    pub fn palette(&self, index: u32, bank: u32, swap: bool) -> u32 {
        let entry = ((index << 2) | bank) ^ if swap { 3 } else { 0 };
        self.word(UPPER as u32 | (entry & 0x3FF))
    }

    pub fn lookup(&self, index: u32, bank: u32, swap: bool, intensity: bool) -> Rgba {
        let entry = self.palette(index, bank, swap);
        if intensity {
            ia16(entry)
        } else {
            rgba16(entry)
        }
    }

    pub fn load(&mut self, memory: &Memory, image: &Image, tile: &Tile, kind: Load, word: u64) {
        if image.size == 0 {
            return;
        }
        let field = |shift: u32| ((word >> shift) & 0xFFF) as i32;
        let (sl, tl, sh, th) = (field(44), field(32), field(12), field(0));
        let tlut = kind == Load::Tlut;
        let (bytes, texels) = match (image.size, tlut) {
            (1, _) => (8, 8),
            (2, true) => (2, 1),
            (2, false) => (8, 4),
            _ => (8, 2),
        };
        let (rows, start, end, step_s, step_t, coordinate_shift) = match kind {
            Load::Block => {
                let row = tl & 0x3FF;
                (row..=row, sl, sh, (0x80 >> image.size) << 16, th << 8, 3)
            }
            _ => {
                let shift = if tlut { 3 } else { 5 };
                (
                    (tl >> 2)..=(th >> 2),
                    sl >> 2,
                    sh >> 2,
                    (0x200 >> image.size) << 16,
                    0,
                    shift,
                )
            }
        };
        for row in rows {
            let row_t = match kind {
                Load::Block => tl << 3,
                _ => (tl << 3) + (row - (tl >> 2)) * 0x20,
            };
            let mut s = (sl << 19) & !0x3FF;
            let mut t = (row_t << 16) & !0x3FF;
            let length = (end - start + 1) & 0xFFF;
            let texel = image
                .width
                .wrapping_mul(row as u32)
                .wrapping_add(start as u32);
            let mut pointer = image.address.wrapping_add(image.bytes(texel));
            for _ in (0..length).step_by(texels) {
                let relative = |value: i32, low: i32| {
                    (i32::from((value >> 16) as i16) - (low << 3)) >> coordinate_shift
                };
                let (ss, st) = (relative(s, tile.s.low), relative(t, tile.t.low));
                let qword = if tlut && image.size == 2 && pointer & 1 == 0 {
                    let short = (u64::from(memory.read8(pointer)) << 8)
                        | u64::from(memory.read8(pointer.wrapping_add(1)));
                    short * 0x0001_0001_0001_0001
                } else {
                    (0..8).fold(0, |qword, index| {
                        (qword << 8) | u64::from(memory.read8(pointer.wrapping_add(index)))
                    })
                };
                self.store(tile, ss, st, qword);
                s = s.wrapping_add(step_s & !0x1F) & !0x1F;
                t = t.wrapping_add(step_t & !0x1F) & !0x1F;
                pointer = pointer.wrapping_add(bytes);
            }
        }
    }

    fn store(&mut self, tile: &Tile, s: i32, t: i32, qword: u64) {
        let base = ((tile.line as i32).wrapping_mul(t) & 0x1FF) + tile.address as i32;
        let shorts = match (tile.size, tile.format) {
            (1, _) | (_, YUV) => s >> 1,
            (2 | 3, _) => s,
            _ => s >> 2,
        } & 0x7FF;
        let odd = t & 1 != 0;
        let flipped = (shorts & 2 != 0) ^ odd;
        let first = ((base << 2) + shorts) & 0x7FD;
        let upper = if first & 0x400 != 0 { UPPER } else { 0 };
        let swap = if odd { 2 } else { 0 };
        let candidates = [0, 1, 2, 3].map(|offset| ((first + offset) & 0x7FF) ^ swap);
        let index = |bank: i32| {
            candidates
                .iter()
                .find(|candidate| *candidate & 3 == bank)
                .map_or(0, |candidate| (*candidate & 0x3FF) as usize)
        };
        let indices = [index(0), index(1), index(2), index(3)];
        let short = |shift: u32| (qword >> shift) as u16;
        let byte = |shift: u32| ((qword >> shift) & 0xFF) as u16;
        let split = match (tile.format, tile.size) {
            (YUV, _) => Some((
                [(byte(56) << 8) | byte(40), (byte(24) << 8) | byte(8)],
                [(byte(48) << 8) | byte(32), (byte(16) << 8) | byte(0)],
            )),
            (RGBA, 3) => Some(([short(48), short(16)], [short(32), short(0)])),
            _ => None,
        };
        match split {
            Some((low, high)) => {
                let (a, b) = if flipped {
                    (indices[2], indices[3])
                } else {
                    (indices[0], indices[1])
                };
                self.words[a] = low[0];
                self.words[b] = low[1];
                self.words[a | UPPER] = high[0];
                self.words[b | UPPER] = high[1];
            }
            None => {
                let order = if odd {
                    [16, 0, 48, 32]
                } else {
                    [48, 32, 16, 0]
                };
                for (index, shift) in indices.iter().zip(order) {
                    self.words[index | upper] = short(shift);
                }
            }
        }
    }

    pub fn copy(&self, tile: &Tile, s: [i32; 4], t: i32, tlut: bool) -> Copied {
        let base = ((((tile.line as i32).wrapping_mul(t)) & 0x1FF) + tile.address as i32) << 4;
        let nibbles = s.map(|s| {
            (match (tile.size, tile.format) {
                (1, _) | (_, YUV) => s << 1,
                (2 | 3, _) => s << 2,
                _ => s,
            }) & 0x1FFF
        });
        let at = |offset: i32| (base + offset) & 0x1FFF;
        let (a, b_high, c, d_high) = (
            at(nibbles[0]),
            at(nibbles[1]),
            at(nibbles[2]),
            at(nibbles[3]),
        );
        let (b_low, d_low) = if tile.format == YUV {
            let b = (a + ((nibbles[1] - nibbles[0]) << 1)) & 0x1FFF;
            (b, (b + nibbles[3] - nibbles[0]) & 0x1FFF)
        } else {
            (b_high, d_high)
        };
        let swap = if t & 1 != 0 { 8 } else { 0 };
        let addresses = [a, b_low, b_high, c, d_low, d_high].map(|address| address ^ swap);
        let upper = addresses.map(|address| address & 0x1000 != 0);
        let nibble = addresses.map(|address| (address & 0xF) as u32);
        let words = addresses.map(|address| address >> 2);
        let banked = |candidates: [i32; 4], high: u32| {
            [0, 1, 2, 3].map(|bank| {
                let index = candidates
                    .iter()
                    .find(|candidate| *candidate & 3 == bank)
                    .map_or(0, |candidate| (*candidate & 0x3FF) as u32);
                self.word(index | high)
            })
        };
        let lower = banked([words[0], words[1], words[3], words[4]], 0);
        let mut shorts = [0; 8];
        for (short, source) in shorts.iter_mut().zip([0, 1, 3, 4]) {
            *short = lower[(nibble[source] >> 2) as usize];
        }
        if tlut {
            for (bank, source) in [0, 1, 3, 4].into_iter().enumerate() {
                let index = color_index(tile, shorts[bank], nibble[source] & 3);
                shorts[bank + 4] = self.word(((index << 2) | bank as u32) | UPPER as u32);
            }
        } else {
            let higher = banked([words[0], words[2], words[3], words[5]], UPPER as u32);
            for (short, source) in shorts[4..].iter_mut().zip([0, 2, 3, 5]) {
                *short = higher[(nibble[source] >> 2) as usize];
            }
        }
        Copied {
            shorts,
            upper,
            nibbles: nibble,
        }
    }
}

#[cfg(test)]
mod tests;
