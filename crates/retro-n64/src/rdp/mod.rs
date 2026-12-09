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
        self.pending.clear();
        match command {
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
