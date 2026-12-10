const CLEAN: u8 = 4;
const SPAN_GAP: usize = 0x1_0000;
const ADDRESS_MASK: usize = 0x00FF_FFFF;
const RGBA: u32 = 0;
const CLAMP: u32 = 0;
const WRAP: u32 = 1;
const FULL: u32 = 2;

const MAGIC: [i32; 16] = [0, 6, 1, 7, 4, 2, 5, 3, 3, 5, 2, 4, 7, 1, 6, 0];
const BAYER: [i32; 16] = [0, 4, 1, 5, 4, 0, 5, 1, 3, 7, 2, 6, 7, 3, 6, 2];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Image {
    pub address: u32,
    pub width: u32,
    pub size: u32,
    pub format: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    const EMPTY: Self = Self {
        start: usize::MAX,
        end: 0,
    };

    pub fn is_empty(self) -> bool {
        self.start >= self.end
    }

    fn distance(self, address: usize) -> usize {
        if self.is_empty() {
            SPAN_GAP
        } else {
            self.start
                .saturating_sub(address)
                .max(address.saturating_sub(self.end))
        }
    }
}

pub struct Memory<'a> {
    rdram: &'a mut [u8],
    hidden: &'a mut Vec<u8>,
    spans: [Span; 2],
}

impl<'a> Memory<'a> {
    pub fn new(rdram: &'a mut [u8], hidden: &'a mut Vec<u8>) -> Self {
        let halves = rdram.len() / 2;
        if hidden.len() != halves {
            hidden.clear();
            hidden.resize(halves, CLEAN);
        }
        Self {
            rdram,
            hidden,
            spans: [Span::EMPTY; 2],
        }
    }

    pub fn written(&self) -> [Span; 2] {
        self.spans
    }

    fn mark(&mut self, address: usize, length: usize) {
        let [first, second] = self.spans;
        let span = &mut self.spans[usize::from(second.distance(address) < first.distance(address))];
        span.start = span.start.min(address);
        span.end = span.end.max(address + length);
    }

    fn bytes<const N: usize>(&self, address: usize) -> Option<[u8; N]> {
        let address = address & ADDRESS_MASK;
        self.rdram
            .get(address..address + N)
            .map(|bytes| bytes.try_into().unwrap())
    }

    fn store(&mut self, address: usize, bytes: &[u8]) {
        let address = address & ADDRESS_MASK;
        if let Some(target) = self.rdram.get_mut(address..address + bytes.len()) {
            target.copy_from_slice(bytes);
            self.mark(address, bytes.len());
        }
    }

    fn hidden_at(&self, index: usize, value: u16) -> u8 {
        match self.hidden[index] {
            CLEAN => (value & 1) as u8 * 3,
            bits => bits,
        }
    }

    pub fn read8(&self, address: u32) -> u8 {
        self.bytes::<1>(address as usize).map_or(0, |[byte]| byte)
    }

    pub fn write8(&mut self, address: u32, value: u8) {
        self.store(address as usize, &[value]);
    }

    pub fn copy8(&mut self, address: u32, value: u8) {
        let address = address as usize & ADDRESS_MASK;
        if address < self.rdram.len() {
            self.rdram[address] = value;
            self.mark(address, 1);
            if address & 1 != 0 {
                self.hidden[address / 2] = CLEAN;
            }
        }
    }

    pub fn read16(&self, index: u32) -> (u16, u8) {
        let address = (index as usize * 2) & ADDRESS_MASK;
        self.bytes::<2>(address).map_or((0, 0), |bytes| {
            let value = u16::from_be_bytes(bytes);
            (value, self.hidden_at(address / 2, value))
        })
    }

    pub fn write16(&mut self, index: u32, value: u16, hidden: u8) {
        let address = (index as usize * 2) & ADDRESS_MASK;
        if address + 2 <= self.rdram.len() {
            self.store(address, &value.to_be_bytes());
            self.hidden[address / 2] = hidden;
        }
    }

    pub fn read32(&self, index: u32) -> u32 {
        self.bytes::<4>(index as usize * 4)
            .map_or(0, u32::from_be_bytes)
    }

    pub fn write32(&mut self, index: u32, value: u32, hidden: [u8; 2]) {
        let address = (index as usize * 4) & ADDRESS_MASK;
        if address + 4 <= self.rdram.len() {
            self.store(address, &value.to_be_bytes());
            self.hidden[address / 2..address / 2 + 2].copy_from_slice(&hidden);
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Read {
    pub color: [i32; 3],
    pub alpha: i32,
    pub coverage: u32,
}

impl Image {
    pub fn fill(&self, memory: &mut Memory, pixel: u32, color: u32) {
        match self.size {
            1 => {
                let address = self.address.wrapping_add(pixel);
                memory.write8(address, (color >> (((address & 3) ^ 3) << 3)) as u8);
            }
            2 => {
                let index = (self.address >> 1).wrapping_add(pixel);
                let value = if index & 1 != 0 { color } else { color >> 16 } as u16;
                memory.write16(index, value, (value & 1) as u8 * 3);
            }
            3 => {
                let index = (self.address >> 2).wrapping_add(pixel);
                let hidden = |bit: u32| u8::from(color & bit != 0) * 3;
                memory.write32(index, color, [hidden(0x10000), hidden(1)]);
            }
            _ => {}
        }
    }

    pub fn read(&self, memory: &Memory, pixel: u32, enabled: bool, previous: [i32; 3]) -> Read {
        let full = Read {
            color: previous,
            alpha: 0xE0,
            coverage: 7,
        };
        match self.size {
            0 => Read {
                color: [0; 3],
                ..full
            },
            1 if enabled => {
                let value = i32::from(memory.read8(self.address.wrapping_add(pixel)));
                Read {
                    color: [value; 3],
                    ..full
                }
            }
            2 if enabled => {
                let (value, hidden) = memory.read16((self.address >> 1).wrapping_add(pixel));
                let value = i32::from(value);
                let (color, coverage) = if self.format == RGBA {
                    let color = [
                        (value >> 8) & 0xF8,
                        (value & 0x7C0) >> 3,
                        (value & 0x3E) << 2,
                    ];
                    (color, ((value & 1) << 2) as u32 | u32::from(hidden))
                } else {
                    ([value >> 8; 3], ((value >> 5) & 7) as u32)
                };
                Read {
                    color,
                    alpha: (coverage << 5) as i32,
                    coverage,
                }
            }
            3 if enabled => {
                let value = memory.read32((self.address >> 2).wrapping_add(pixel));
                let channel = |shift: u32| ((value >> shift) & 0xFF) as i32;
                Read {
                    color: [channel(24), channel(16), channel(8)],
                    alpha: (value & 0xE0) as i32,
                    coverage: (value >> 5) & 7,
                }
            }
            _ => full,
        }
    }

    pub fn write(&self, memory: &mut Memory, pixel: u32, color: [i32; 3], coverage: u32) {
        let [r, g, b] = color.map(|channel| channel as u32);
        match self.size {
            0 => memory.write8(self.address.wrapping_add(pixel), 0),
            1 => {
                let address = self.address.wrapping_add(pixel);
                memory.write8(address, if address & 1 != 0 { g } else { r } as u8);
            }
            2 => {
                let index = (self.address >> 1).wrapping_add(pixel);
                let (value, hidden) = if self.format == RGBA {
                    let value = ((r & !7) << 8) | ((g & !7) << 3) | ((b & !7) >> 2);
                    (value | (coverage >> 2), coverage & 3)
                } else {
                    ((r << 8) | (coverage << 5), 0)
                };
                memory.write16(index, value as u16, hidden as u8);
            }
            _ => {
                let index = (self.address >> 2).wrapping_add(pixel);
                let value = (r << 24) | (g << 16) | (b << 8) | (coverage << 5);
                memory.write32(index, value, [u8::from(g & 1 != 0) * 3, 0]);
            }
        }
    }
}

pub fn final_coverage(destination: u32, blend: bool, coverage: u32, memory: u32) -> u32 {
    match destination {
        CLAMP => {
            let sum = if blend {
                coverage + memory
            } else {
                coverage.wrapping_sub(1)
            };
            if sum & 8 != 0 { 7 } else { sum & 7 }
        }
        WRAP => (coverage + memory) & 7,
        FULL => 7,
        _ => memory,
    }
}

pub fn dither_values(
    mode: u32,
    x: i32,
    y: i32,
    noise: i32,
    random: &mut impl FnMut() -> i32,
) -> (i32, i32) {
    let index = (((y & 3) << 2) | (x & 3)) as usize;
    let (rgb_mode, alpha_mode) = (mode >> 2, mode & 3);
    let pattern = if rgb_mode & 1 != 0 { BAYER } else { MAGIC }[index];
    let color = match rgb_mode {
        0 => MAGIC[index],
        1 => BAYER[index],
        2 => random(),
        _ => 7,
    };
    let alpha = match alpha_mode {
        0 => pattern,
        1 => !pattern & 7,
        2 => (noise >> 6) & 7,
        _ => 0,
    };
    (color, alpha)
}

pub fn dither(mode: u32, color: [i32; 3], value: i32) -> [i32; 3] {
    let mut output = color;
    for (channel, component) in output.iter_mut().enumerate() {
        let threshold = if mode == 2 {
            (value >> (3 * channel)) & 7
        } else {
            value
        };
        if threshold < (*component & 7) {
            *component = if *component > 247 {
                255
            } else {
                (*component & 0xF8) + 8
            };
        }
    }
    output
}

#[cfg(test)]
mod tests;
