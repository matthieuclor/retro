use super::{
    ALPHA_COMPARE, RANDOM_ALPHA, Rdp,
    edge::Primitive,
    framebuffer::Memory,
    lod::texture,
    render::{noise, rows, texture_step},
    texture::{TLUT, TLUT_INTENSITY, saturated},
    tile::{COLOR_INDEX, INTENSITY_ALPHA, RGBA, Tile, YUV},
};

fn replicate(tile: &Tile, format: u32, size: u32, short: u32, nibble: u32) -> u32 {
    match size {
        0 => {
            let value = (short >> ((nibble ^ 3) << 2)) & 0xF;
            match format {
                COLOR_INDEX => (tile.palette << 4) | value,
                INTENSITY_ALPHA => {
                    let doubled = (value << 4) | value;
                    (doubled & 0xE0) | ((doubled & 0xE0) >> 3) | ((doubled & 0xC0) >> 6)
                }
                _ => (value << 4) | value,
            }
        }
        1 => {
            let shift = ((nibble ^ 3) | 1) << 2;
            let high = (short >> shift) & 0xF;
            if format == INTENSITY_ALPHA {
                (high << 4) | high
            } else {
                (high << 4) | ((short >> (shift & !4)) & 0xF)
            }
        }
        _ => (short >> 8) & 0xFF,
    }
}

impl Rdp {
    pub(super) fn copy(&mut self, primitive: &Primitive, memory: &mut Memory) {
        let size = self.color_image.size;
        if size == 3 {
            return;
        }
        let direction = if primitive.flip { 1 } else { -1 };
        let step = primitive.step.map(|step| step * direction);
        let advance = if size == 0 { 8 } else { 16 >> size };
        let pixel_bytes = if size == 0 { 1 } else { 1 << (size - 1) };
        let bytes = |pixel: u32| {
            if size == 0 {
                pixel
            } else {
                (pixel << size) >> 1
            }
        };
        for span in rows(primitive) {
            let mut values = span.values;
            let address = |x: i32| {
                self.color_image
                    .address
                    .wrapping_add(bytes(self.pixel(span.y, x)))
            };
            let (mut pointer, end) = (address(span.right), address(span.left));
            let length = (span.left - span.right) * direction;
            for _ in (0..=length).step_by(advance) {
                let qword =
                    self.copy_texels(saturated(self.divided(texture(&values))), primitive.tile);
                let qword = if size == 0 { 0 } else { qword };
                let mask = self.copy_mask(qword, size, pointer, span.y);
                let remaining = (end.wrapping_sub(pointer) as i32) * direction + pixel_bytes;
                for offset in 0..remaining.clamp(0, 8) {
                    let bit = 7 - offset;
                    if mask & (1 << bit) != 0 {
                        let target = pointer.wrapping_add_signed(offset * direction);
                        memory.copy8(target, (qword >> (bit * 8)) as u8);
                    }
                }
                values = texture_step(&values, &step);
                pointer = pointer.wrapping_add_signed(8 * direction);
            }
        }
    }

    fn copy_mask(&self, qword: u64, size: u32, pointer: u32, y: i32) -> u32 {
        if !self.modes.flag(ALPHA_COMPARE) {
            return 0xFF;
        }
        match size {
            2 => [48, 32, 16, 0]
                .into_iter()
                .enumerate()
                .filter(|(_, shift)| (qword >> shift) & 1 != 0)
                .fold(0, |mask, (index, _)| mask | (0xC0 >> (index * 2))),
            1 => {
                let dithered = self.modes.flag(RANDOM_ALPHA);
                let threshold = if dithered {
                    noise(pointer as i32, y, self.frame, 3) & 0xFF
                } else {
                    self.blend_color[3]
                };
                [24, 16, 8, 0]
                    .into_iter()
                    .enumerate()
                    .filter(|(index, shift)| {
                        let rotate = (index * 2) as u32;
                        let current = if dithered {
                            ((threshold >> rotate) | (threshold << (8 - rotate))) & 0xFF
                        } else {
                            threshold
                        };
                        ((qword >> shift) & 0xFF) as i32 >= current
                    })
                    .fold(0, |mask, (index, _)| mask | (0xC0 >> (index * 2)))
            }
            _ => 0,
        }
    }

    fn copy_texels(&self, (s, t): (i32, i32), index: usize) -> u64 {
        let tile = &self.tiles[index & 7];
        let tlut = self.modes.flag(TLUT);
        let (format, size) = if !tlut {
            (tile.format, tile.size)
        } else if self.modes.flag(TLUT_INTENSITY) {
            (INTENSITY_ALPHA, 2)
        } else {
            (RGBA, 2)
        };
        let s = tile.s.relative(tile.s.shift(s).0) >> 5;
        let t = tile.t.mask(tile.t.relative(tile.t.shift(t).0) >> 5);
        let s = [0, 1, 2, 3].map(|offset| tile.s.mask(s + offset));
        let copied = self.tmem.copy(tile, s, t, tlut);
        let shorts = copied.shorts;
        let large = format == YUV || (format == RGBA && size == 3);
        let [a, b, c, d] = if tlut {
            [shorts[4], shorts[5], shorts[6], shorts[7]]
        } else if large {
            [shorts[0], shorts[1], shorts[2], shorts[3]]
        } else {
            [(0, 0), (1, 1), (3, 2), (4, 3)]
                .map(|(source, low)| shorts[if copied.upper[source] { low + 4 } else { low }])
        };
        let low = (c << 16) | d;
        let high = if size == 2 {
            (a << 16) | b
        } else {
            [(a, 0), (b, 1), (c, 3), (d, 4)]
                .into_iter()
                .fold(0, |high, (short, source)| {
                    (high << 8) | replicate(tile, format, size, short, copied.nibbles[source] & 3)
                })
        };
        (u64::from(high) << 32) | u64::from(low)
    }
}

#[cfg(test)]
mod tests;
