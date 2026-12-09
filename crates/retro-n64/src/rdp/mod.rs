const FILL: u64 = 3;
const ADDRESS_MASK: u32 = 0x00FF_FFFF;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Rectangle {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl Rectangle {
    fn decode(word: u64, lower_right_first: bool) -> Self {
        let field = |shift: u32| ((word >> shift) & 0xFFF) as u32;
        let (high, low) = ((field(44), field(32)), (field(12), field(0)));
        let ((left, top), (right, bottom)) = if lower_right_first {
            (low, high)
        } else {
            (high, low)
        };
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Image {
    address: u32,
    width: u32,
    size: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rdp {
    pending: Vec<u64>,
    cycle_type: u64,
    scissor: Rectangle,
    color_image: Image,
    fill_color: u32,
}

fn length(command: u64) -> usize {
    match command {
        0x08..=0x0F => {
            let shade = if command & 4 != 0 { 8 } else { 0 };
            let texture = if command & 2 != 0 { 8 } else { 0 };
            let depth = if command & 1 != 0 { 2 } else { 0 };
            4 + shade + texture + depth
        }
        0x24 | 0x25 => 2,
        _ => 1,
    }
}

impl Rdp {
    pub fn push(&mut self, word: u64, rdram: &mut [u8]) -> bool {
        self.pending.push(word);
        let command = (self.pending[0] >> 56) & 0x3F;
        if self.pending.len() < length(command) {
            return false;
        }
        let words = std::mem::take(&mut self.pending);
        match command {
            0x08..=0x0F => self.triangle(&words, rdram),
            0x29 => return true,
            0x2D => self.scissor = Rectangle::decode(word, false),
            0x2F => self.cycle_type = (word >> 52) & 3,
            0x36 => self.fill_rectangle(Rectangle::decode(word, true), rdram),
            0x37 => self.fill_color = word as u32,
            0x3F => {
                self.color_image = Image {
                    address: word as u32 & ADDRESS_MASK,
                    width: ((word >> 32) & 0x3FF) as u32 + 1,
                    size: ((word >> 51) & 3) as u32,
                };
            }
            _ => {}
        }
        false
    }

    fn triangle(&self, words: &[u64], rdram: &mut [u8]) {
        if self.cycle_type != FILL {
            return;
        }
        let header = words[0];
        let left_major = header & (1 << 55) != 0;
        let y = |shift: u32| (((header >> shift) as i32) << 18) >> 18;
        let (low, middle, high) = (y(32), y(16), y(0));
        let edge = |word: u64| (i64::from((word >> 32) as i32), i64::from(word as i32 >> 2));
        let (low_x, low_step) = edge(words[1]);
        let (major_x, major_step) = edge(words[2]);
        let (middle_x, middle_step) = edge(words[3]);
        let start = high & !3;
        let scissor = self.scissor;
        let first_row = (high >> 2).max((scissor.top >> 2) as i32);
        let last_row = (((low - 1) >> 2) + 1).min((scissor.bottom >> 2) as i32);
        let first_column = i64::from(scissor.left >> 2);
        let last_column = i64::from(scissor.right >> 2) - 1;
        for row in first_row..last_row {
            let mut span: Option<(i64, i64)> = None;
            for line in row * 4..row * 4 + 4 {
                if line < high || line >= low {
                    continue;
                }
                let major = major_x + major_step * i64::from(line - start);
                let minor = if line < middle {
                    middle_x + middle_step * i64::from(line - start)
                } else {
                    low_x + low_step * i64::from(line - middle)
                };
                let (left, right) = if left_major {
                    (major, minor)
                } else {
                    (minor, major)
                };
                if left < right {
                    let (first, last) = (left >> 16, (right - 1) >> 16);
                    span = Some(
                        span.map_or((first, last), |(from, to)| (from.min(first), to.max(last))),
                    );
                }
            }
            if let Some((from, to)) = span {
                for x in from.max(first_column)..=to.min(last_column) {
                    self.fill_pixel(x as u32, row as u32, rdram);
                }
            }
        }
    }

    fn fill_rectangle(&self, edges: Rectangle, rdram: &mut [u8]) {
        if self.cycle_type != FILL {
            return;
        }
        let scissor = self.scissor;
        let left = (edges.left >> 2).max(scissor.left >> 2);
        let top = (edges.top >> 2).max(scissor.top >> 2);
        let right = ((edges.right >> 2) + 1).min(scissor.right >> 2);
        let bottom = ((edges.bottom >> 2) + 1).min(scissor.bottom >> 2);
        for y in top..bottom {
            for x in left..right {
                self.fill_pixel(x, y, rdram);
            }
        }
    }

    fn fill_pixel(&self, x: u32, y: u32, rdram: &mut [u8]) {
        let image = self.color_image;
        let pixel = y * image.width + x;
        let color = self.fill_color;
        let bytes = color.to_be_bytes();
        let (offset, value) = match image.size {
            1 => (pixel, &bytes[(x & 3) as usize..][..1]),
            2 => (pixel * 2, &bytes[((x & 1) * 2) as usize..][..2]),
            3 => (pixel * 4, &bytes[..]),
            _ => return,
        };
        let start = (image.address + offset) as usize;
        if let Some(target) = rdram.get_mut(start..start + value.len()) {
            target.copy_from_slice(value);
        }
    }
}

#[cfg(test)]
mod tests;
