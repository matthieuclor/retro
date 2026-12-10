pub const RGBA: u32 = 0;
pub const YUV: u32 = 1;
pub const COLOR_INDEX: u32 = 2;
pub const INTENSITY_ALPHA: u32 = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Axis {
    pub clamp: bool,
    pub mirror: bool,
    pub mask: u32,
    pub shift: u32,
    pub low: i32,
    pub high: i32,
}

impl Axis {
    fn decode(bits: u64) -> Self {
        Self {
            clamp: bits & 0x200 != 0,
            mirror: bits & 0x100 != 0,
            mask: ((bits >> 4) & 0xF) as u32,
            shift: (bits & 0xF) as u32,
            ..Self::default()
        }
    }

    pub fn shift(&self, coordinate: i32) -> (i32, bool) {
        let shifted = if self.shift < 11 {
            i32::from(coordinate as i16) >> self.shift
        } else {
            i32::from((coordinate << (16 - self.shift)) as i16)
        };
        (shifted, (shifted >> 3) >= self.high)
    }

    pub fn relative(&self, coordinate: i32) -> i32 {
        coordinate - (self.low << 3)
    }

    pub fn clamp(&self, coordinate: i32, maximum: bool) -> (i32, i32) {
        let fraction = coordinate & 0x1F;
        if !(self.clamp || self.mask == 0) {
            (coordinate >> 5, fraction)
        } else if maximum {
            (((self.high >> 2) - (self.low >> 2)) & 0x3FF, 0)
        } else if coordinate & 0x10000 == 0 {
            (coordinate >> 5, fraction)
        } else {
            (0, 0)
        }
    }

    fn bits(&self) -> i32 {
        (0xFFFF >> (16 - self.mask)) & 0x3FF
    }

    fn wrap(&self, coordinate: i32) -> i32 {
        (coordinate >> self.mask.min(10)) & 1
    }

    pub fn mask(&self, coordinate: i32) -> i32 {
        if self.mask == 0 {
            return coordinate;
        }
        let mirrored = if self.mirror {
            coordinate ^ -self.wrap(coordinate)
        } else {
            coordinate
        };
        mirrored & self.bits()
    }

    pub fn coupled(&self, coordinate: i32, limit: i32) -> (i32, i32) {
        if self.mask == 0 {
            return (coordinate, 1);
        }
        let bits = self.bits();
        let masked = self.mask(coordinate);
        let next = if !self.mirror {
            if masked == bits { -(masked & limit) } else { 1 }
        } else {
            let wrap = self.wrap(coordinate);
            if (masked - wrap) & bits == bits {
                0
            } else {
                1 - (wrap << 1)
            }
        };
        (masked, next)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tile {
    pub format: u32,
    pub size: u32,
    pub line: u32,
    pub address: u32,
    pub palette: u32,
    pub s: Axis,
    pub t: Axis,
}

impl Tile {
    pub fn set(&mut self, word: u64) {
        let field = |shift: u32, mask: u64| ((word >> shift) & mask) as u32;
        let (s, t) = (self.s, self.t);
        *self = Self {
            format: field(53, 7),
            size: field(51, 3),
            line: field(41, 0x1FF),
            address: field(32, 0x1FF),
            palette: field(20, 0xF),
            s: Axis {
                low: s.low,
                high: s.high,
                ..Axis::decode(word)
            },
            t: Axis {
                low: t.low,
                high: t.high,
                ..Axis::decode(word >> 10)
            },
        };
    }

    pub fn resize(&mut self, word: u64) {
        let field = |shift: u32| ((word >> shift) & 0xFFF) as i32;
        self.s.low = field(44);
        self.t.low = field(32);
        self.s.high = field(12);
        self.t.high = field(0);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Image {
    pub format: u32,
    pub size: u32,
    pub width: u32,
    pub address: u32,
}

impl Image {
    pub fn decode(word: u64) -> Self {
        Self {
            format: ((word >> 53) & 7) as u32,
            size: ((word >> 51) & 3) as u32,
            width: ((word >> 32) & 0x3FF) as u32 + 1,
            address: (word & 0x00FF_FFFF) as u32,
        }
    }

    pub fn bytes(&self, texels: u32) -> u32 {
        (texels << self.size) >> 1
    }
}

#[cfg(test)]
mod tests;
