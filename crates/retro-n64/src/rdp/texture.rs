use std::array::from_fn;

use super::{
    Rdp,
    combiner::Rgba,
    lod::{Coordinates, Position},
    tile::{Tile, YUV},
};

pub const PERSPECTIVE: u32 = 51;
pub const TLUT: u32 = 47;
pub const TLUT_INTENSITY: u32 = 46;
pub const FILTERED: u32 = 45;
const MID_TEXEL: u32 = 44;
const BILERP: [u32; 2] = [43, 42];
const CONVERT: u32 = 41;

const POINTS: [i32; 64] = [
    0x4000, 0x3F04, 0x3E10, 0x3D22, 0x3C3C, 0x3B5D, 0x3A83, 0x39B1, 0x38E4, 0x381C, 0x375A, 0x369D,
    0x35E5, 0x3532, 0x3483, 0x33D9, 0x3333, 0x3291, 0x31F4, 0x3159, 0x30C3, 0x3030, 0x2FA1, 0x2F15,
    0x2E8C, 0x2E06, 0x2D83, 0x2D03, 0x2C86, 0x2C0B, 0x2B93, 0x2B1E, 0x2AAB, 0x2A3A, 0x29CC, 0x2960,
    0x28F6, 0x288E, 0x2828, 0x27C4, 0x2762, 0x2702, 0x26A4, 0x2648, 0x25ED, 0x2594, 0x253D, 0x24E7,
    0x2492, 0x243F, 0x23EE, 0x239E, 0x234F, 0x2302, 0x22B6, 0x226C, 0x2222, 0x21DA, 0x2193, 0x214D,
    0x2108, 0x20C5, 0x2082, 0x2041,
];

const SLOPES: [i32; 64] = [
    0xF03, 0xF0B, 0xF11, 0xF19, 0xF20, 0xF25, 0xF2D, 0xF32, 0xF37, 0xF3D, 0xF42, 0xF47, 0xF4C,
    0xF50, 0xF55, 0xF59, 0xF5D, 0xF62, 0xF64, 0xF69, 0xF6C, 0xF70, 0xF73, 0xF76, 0xF79, 0xF7C,
    0xF7F, 0xF82, 0xF84, 0xF87, 0xF8A, 0xF8C, 0xF8E, 0xF91, 0xF93, 0xF95, 0xF97, 0xF99, 0xF9B,
    0xF9D, 0xF9F, 0xFA1, 0xFA3, 0xFA4, 0xFA6, 0xFA8, 0xFA9, 0xFAA, 0xFAC, 0xFAE, 0xFAF, 0xFB0,
    0xFB2, 0xFB3, 0xFB5, 0xFB5, 0xFB7, 0xFB8, 0xFB9, 0xFBA, 0xFBC, 0xFBC, 0xFBE, 0xFBE,
];

fn signed16(value: i32) -> i32 {
    i32::from(value as i16)
}

fn signed9(value: i32) -> i32 {
    (value << 23) >> 23
}

pub fn reciprocal(w: i32) -> (u32, i32) {
    let w = w & 0x7FFF;
    let shift = ((w as u32) << 17).leading_zeros().min(14);
    let normalized = (w << shift) & 0x3FFF;
    let (index, fraction) = ((normalized >> 8) as usize, (normalized & 0xFF) << 2);
    let slope = (SLOPES[index] | !0x3FF) + 1;
    (shift, (((slope * fraction) >> 10) + POINTS[index]) & 0x7FFF)
}

fn project(product: i32, shift: u32, carry: bool) -> i32 {
    let mask = ((1 << 30) - 1) & -((1 << 29) >> shift);
    let outside = product & mask;
    let (value, checked) = if shift != 14 {
        let shifted = product >> (13 - shift);
        (shifted, shifted)
    } else {
        (product << 1, product)
    };
    let mut range = if outside != mask && outside != 0 {
        if checked & (1 << 29) == 0 {
            2 << 17
        } else {
            1 << 17
        }
    } else {
        0
    };
    if carry {
        range |= 2 << 17;
    }
    (value & 0x1FFFF) | range
}

pub fn divide(s: i32, t: i32, w: i32, perspective: bool) -> (i32, i32) {
    if !perspective {
        return (signed16(s) & 0x1FFFF, signed16(t) & 0x1FFFF);
    }
    let carry = signed16(w) <= 0;
    let (shift, reciprocal) = reciprocal(w);
    (
        project(signed16(s) * reciprocal, shift, carry),
        project(signed16(t) * reciprocal, shift, carry),
    )
}

pub fn saturate(coordinate: i32) -> i32 {
    if coordinate & 0x40000 != 0 {
        0x7FFF
    } else if coordinate & 0x20000 != 0 {
        0x8000
    } else {
        match coordinate & 0x18000 {
            0x8000 => 0x7FFF,
            0x10000 => 0x8000,
            _ => coordinate & 0xFFFF,
        }
    }
}

pub fn saturated((s, t): Coordinates) -> Coordinates {
    (saturate(s), saturate(t))
}

fn filter(
    texels: [Rgba; 4],
    fractions: [i32; 4],
    t: i32,
    uppers: [bool; 4],
    mid: bool,
    convert: Option<[i32; 3]>,
) -> Rgba {
    from_fn(|channel| {
        let s = fractions[channel];
        interpolate(
            texels.map(|texel| texel[channel]),
            (s, t),
            uppers[channel],
            mid && s == 0x10,
            convert,
        )
    })
}

#[inline(always)]
fn interpolate(
    texels: [i32; 4],
    (s, t): (i32, i32),
    upper: bool,
    center: bool,
    convert: Option<[i32; 3]>,
) -> i32 {
    let [c0, c1, c2, c3] = texels;
    let middle = ((!c3 + c0) << 6) + 0xC0;
    match convert {
        None if center => c3 + ((((c1 + c2) << 6) - (c3 << 7) + middle) >> 8),
        None if upper => c3 + (((0x20 - s) * (c2 - c3) + (0x20 - t) * (c1 - c3) + 0x10) >> 5),
        None => c0 + ((s * (c1 - c0) + t * (c2 - c0) + 0x10) >> 5),
        Some([r, g, b]) if center => b + ((r * (c2 - c3) + g * (c1 - c3) + middle) >> 8),
        Some([r, g, b]) if upper => b + ((r * (c2 - c3) + g * (c1 - c3) + 0x80) >> 8),
        Some([r, g, b]) => b + ((r * (c1 - c0) + g * (c2 - c0) + 0x80) >> 8),
    }
}

impl Rdp {
    fn quad(
        &self,
        tile: &Tile,
        (s, sd): (i32, i32),
        (t, td): (i32, i32),
        uppers: (bool, bool),
    ) -> [Rgba; 4] {
        let tlut = self.modes.flag(TLUT);
        let filtered = self.modes.flag(FILTERED);
        let (sd, td) = if filtered { (sd, td) } else { (0, 0) };
        let next = (t & 0xFF) + td;
        let positions = [(0, t), (1, t), (0, next), (1, next)];
        let (upper, upper_rg) = uppers;
        let yuv = tile.format == YUV;
        let packed = yuv && tile.size < 2;
        let mut texels = [[0; 4]; 4];
        if !tlut && !yuv {
            return self.tmem.quad(tile, [s, s + sd], [t, next]);
        }
        if !tlut {
            for (texel, (column, row)) in texels.iter_mut().zip(positions) {
                let offset = sd * column;
                *texel = if packed {
                    self.tmem.texel(tile, s + offset * 2, row)
                } else {
                    self.tmem.texel_with_chroma(tile, s + offset, row, offset)
                };
            }
            if !packed {
                return texels;
            }
        } else {
            let step = if yuv { sd * 2 } else { sd };
            let intensity = self.modes.flag(TLUT_INTENSITY);
            let indices = self.tmem.palette_indices(tile, [s, s + step], [t, next]);
            for (bank, index) in indices.into_iter().enumerate() {
                texels[bank] = self.tmem.lookup(index, bank as u32, upper_rg, intensity);
            }
        }
        if upper != upper_rg {
            let original = texels;
            for (bank, texel) in texels.iter_mut().enumerate() {
                texel[2] = original[3 - bank][2];
                texel[3] = original[3 - bank][3];
            }
        }
        texels
    }

    fn convert_color(&self, uv: Rgba, y: i32) -> Rgba {
        let [k0, k1, k2, k3] = self.convert;
        [
            y + ((k0 * uv[1] + 0x80) >> 8),
            y + ((k1 * uv[0] + k2 * uv[1] + 0x80) >> 8),
            y + ((k3 * uv[0] + 0x80) >> 8),
            y,
        ]
    }

    pub(super) fn sample(
        &self,
        (s, t): (i32, i32),
        index: usize,
        cycle: usize,
        previous: Rgba,
    ) -> Rgba {
        let tile = &self.tiles[index & 7];
        let (s, max_s) = tile.s.shift(s);
        let (t, max_t) = tile.t.shift(t);
        let (s, t) = (tile.s.relative(s), tile.t.relative(t));
        let bilerp = self.modes.flag(BILERP[cycle]);
        let convert = cycle == 1 && self.modes.flag(CONVERT);
        let signed = [
            signed9(previous[0]),
            signed9(previous[1]),
            signed9(previous[2]),
            previous[3],
        ];
        if !(self.modes.flag(FILTERED) || self.modes.flag(TLUT)) {
            let s = tile.s.mask(tile.s.clamp(s, max_s).0);
            let t = tile.t.mask(tile.t.clamp(t, max_t).0);
            if bilerp {
                if convert {
                    return [previous[2]; 4];
                }
                let texel = self.tmem.texel(tile, s, t);
                return [texel[0] & 0x1FF, texel[1] & 0x1FF, texel[2], texel[3]];
            }
            let texel = if convert {
                signed
            } else {
                self.tmem.texel(tile, s, t)
            };
            let color = self.convert_color(texel, texel[2]);
            return [
                color[0] & 0x1FF,
                color[1] & 0x1FF,
                color[2] & 0x1FF,
                texel[2] & 0x1FF,
            ];
        }
        let (s, s_fraction) = tile.s.clamp(s, max_s);
        let (t, t_fraction) = tile.t.clamp(t, max_t);
        let (s, s_next) = tile.s.coupled(s, 0x3FF);
        let (t, t_next) = tile.t.coupled(t, 0xFF);
        let upper = (s_fraction + t_fraction) & 0x20 != 0;
        let rg_fraction = if tile.format == YUV {
            (s_fraction >> 1) | ((s & 1) << 4)
        } else {
            s_fraction
        };
        let upper_rg = (rg_fraction + t_fraction) & 0x20 != 0;
        let texels = if bilerp || !convert {
            self.quad(tile, (s, s_next), (t, t_next), (upper, upper_rg))
        } else {
            [signed; 4]
        };
        let color = if bilerp {
            let mid = self.modes.flag(MID_TEXEL) && t_fraction == 0x10;
            let factors = convert.then_some([signed[0], signed[1], signed[2]]);
            let fractions = [rg_fraction, rg_fraction, s_fraction, s_fraction];
            let uppers = [upper_rg, upper_rg, upper, upper];
            filter(texels, fractions, t_fraction, uppers, mid, factors)
        } else {
            let pick = |upper: bool| if upper { texels[3] } else { texels[0] };
            self.convert_color(pick(upper_rg), pick(upper)[2])
        };
        color.map(|channel| channel & 0x1FF)
    }

    pub(super) fn divided(&self, [s, t, w]: Position) -> Coordinates {
        divide(s >> 16, t >> 16, w >> 16, self.modes.flag(PERSPECTIVE))
    }

    pub(super) fn texel_at(
        &self,
        coordinates: Coordinates,
        index: usize,
        cycle: usize,
        previous: Rgba,
    ) -> Rgba {
        self.sample(saturated(coordinates), index, cycle, previous)
    }
}

#[cfg(test)]
mod tests;
