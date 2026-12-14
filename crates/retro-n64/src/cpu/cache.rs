pub(crate) const LINES: usize = 512;
pub(crate) const VALID: u32 = 1;
pub(crate) const DIRTY: u32 = 2;
pub(crate) const INSTRUCTION_LINE: u32 = 32;
pub(crate) const DATA_LINE: u32 = 16;
pub(crate) const INSTRUCTION_MISS: u64 = 48;
pub(crate) const DATA_MISS: u64 = 36;
pub(crate) const WRITEBACK: u64 = 36;
pub(crate) const UNCACHED_WORD: u64 = 32;
pub(crate) const UNCACHED_DOUBLEWORD: u64 = 33;
pub(crate) const UNCACHED_WRITE: u64 = 12;
pub(crate) const UNCACHED_SEGMENT: u32 = 0xA000_0000;
pub(crate) const SEGMENT_BITS: u32 = 0xE000_0000;
pub(crate) const RDRAM_END: u32 = 0x03F0_0000;
pub(crate) const INSTRUCTION_BYTES: usize = 0;
pub(crate) const DATA_BYTES: usize = 4 * LINES;

const INDEX_MASK: u32 = LINES as u32 - 1;
const INSTRUCTION_CACHE: u32 = 0;
pub(crate) const DATA_CACHE: u32 = 1;
pub(crate) const INDEX_INVALIDATE: u32 = 0;
pub(crate) const INDEX_STORE_TAG: u32 = 2;
pub(crate) const CREATE_DIRTY: u32 = 3;
pub(crate) const HIT_INVALIDATE: u32 = 4;
pub(crate) const FILL_OR_WRITEBACK_INVALIDATE: u32 = 5;
pub(crate) const HIT_WRITEBACK: u32 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct Caches {
    instruction: [u32; LINES],
    data: [u32; LINES],
}

impl Default for Caches {
    fn default() -> Self {
        Self {
            instruction: [0; LINES],
            data: [0; LINES],
        }
    }
}

pub(crate) fn cached(address: u64) -> bool {
    address as u32 & SEGMENT_BITS != UNCACHED_SEGMENT
}

fn instruction_index(address: u64) -> usize {
    ((address as u32 / INSTRUCTION_LINE) & INDEX_MASK) as usize
}

fn data_index(address: u64) -> usize {
    ((address as u32 / DATA_LINE) & INDEX_MASK) as usize
}

fn instruction_tag(physical: u32) -> u32 {
    physical & !(INSTRUCTION_LINE - 1) | VALID
}

fn data_tag(physical: u32) -> u32 {
    physical & !(DATA_LINE - 1) | VALID
}

impl Caches {
    pub(crate) fn fetch(&mut self, address: u64, physical: u32) -> u64 {
        if !cached(address) {
            return if physical < RDRAM_END {
                UNCACHED_WORD
            } else {
                0
            };
        }
        let line = &mut self.instruction[instruction_index(address)];
        let tag = instruction_tag(physical);
        if *line == tag {
            return 0;
        }
        *line = tag;
        INSTRUCTION_MISS
    }

    pub(crate) fn access(&mut self, address: u64, physical: u32, size: u64, store: bool) -> u64 {
        if !cached(address) {
            return match (physical < RDRAM_END, store, size) {
                (false, _, _) => 0,
                (true, true, _) => UNCACHED_WRITE,
                (true, false, 8) => UNCACHED_DOUBLEWORD,
                (true, false, _) => UNCACHED_WORD,
            };
        }
        let line = &mut self.data[data_index(address)];
        let tag = data_tag(physical);
        let dirty = if store { DIRTY } else { 0 };
        if *line | DIRTY == tag | DIRTY {
            *line |= dirty;
            return 0;
        }
        let cost = DATA_MISS + if *line & DIRTY != 0 { WRITEBACK } else { 0 };
        *line = tag | dirty;
        cost
    }

    pub(crate) fn operate(&mut self, operation: u32, address: u64, physical: u32) -> u64 {
        match operation & 3 {
            INSTRUCTION_CACHE => {}
            DATA_CACHE => return self.operate_data(operation >> 2, address, physical),
            _ => return 0,
        }
        let line = &mut self.instruction[instruction_index(address)];
        let hit = *line == instruction_tag(physical);
        match operation >> 2 {
            INDEX_INVALIDATE | INDEX_STORE_TAG => *line = 0,
            HIT_INVALIDATE if hit => *line = 0,
            FILL_OR_WRITEBACK_INVALIDATE => {
                *line = instruction_tag(physical);
                return INSTRUCTION_MISS;
            }
            _ => {}
        }
        0
    }

    #[cfg(test)]
    pub(crate) fn raw(&self) -> Vec<u8> {
        self.instruction
            .iter()
            .chain(&self.data)
            .flat_map(|tag| tag.to_le_bytes())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn set_raw(&mut self, bytes: &[u8]) {
        let mut tags = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk));
        self.instruction = std::array::from_fn(|_| tags.next().unwrap_or_default());
        self.data = std::array::from_fn(|_| tags.next().unwrap_or_default());
    }

    fn operate_data(&mut self, operation: u32, address: u64, physical: u32) -> u64 {
        let line = &mut self.data[data_index(address)];
        let tag = data_tag(physical);
        let hit = *line | DIRTY == tag | DIRTY;
        let writeback = if *line & DIRTY != 0 { WRITEBACK } else { 0 };
        match operation {
            INDEX_INVALIDATE => {
                *line = 0;
                writeback
            }
            INDEX_STORE_TAG => {
                *line = 0;
                0
            }
            CREATE_DIRTY => {
                let cost = if hit { 0 } else { writeback };
                *line = tag | DIRTY;
                cost
            }
            HIT_INVALIDATE if hit => {
                *line = 0;
                0
            }
            FILL_OR_WRITEBACK_INVALIDATE if hit => {
                *line = 0;
                writeback
            }
            HIT_WRITEBACK if hit => {
                *line &= !DIRTY;
                writeback
            }
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KSEG0: u64 = 0xFFFF_FFFF_8000_1000;
    const KSEG1: u64 = 0xFFFF_FFFF_A000_1000;

    #[test]
    fn charges_an_instruction_line_once_until_another_line_takes_its_place() {
        let mut caches = Caches::default();

        assert_eq!(caches.fetch(KSEG0, 0x1000), INSTRUCTION_MISS);
        assert_eq!(caches.fetch(KSEG0 + 0x1C, 0x101C), 0);
        assert_eq!(caches.fetch(KSEG0 + 0x4000, 0x5000), INSTRUCTION_MISS);
        assert_eq!(caches.fetch(KSEG0, 0x1000), INSTRUCTION_MISS);
    }

    #[test]
    fn charges_uncached_fetches_from_rdram_only() {
        let mut caches = Caches::default();

        assert_eq!(caches.fetch(KSEG1, 0x1000), UNCACHED_WORD);
        assert_eq!(caches.fetch(0xFFFF_FFFF_A400_0040, 0x0400_0040), 0);
    }

    #[test]
    fn writes_dirty_data_lines_back_when_they_are_replaced() {
        let mut caches = Caches::default();

        assert_eq!(caches.access(KSEG0, 0x1000, 4, false), DATA_MISS);
        assert_eq!(caches.access(KSEG0 + 8, 0x1008, 4, true), 0);
        assert_eq!(
            caches.access(KSEG0 + 0x2000, 0x3000, 4, false),
            DATA_MISS + WRITEBACK
        );
        assert_eq!(caches.access(KSEG0 + 0x4000, 0x5000, 4, true), DATA_MISS);
        assert_eq!(caches.access(KSEG0 + 0x4000, 0x5000, 4, false), 0);
    }

    #[test]
    fn charges_uncached_data_by_direction_and_width() {
        let mut caches = Caches::default();

        assert_eq!(caches.access(KSEG1, 0x1000, 4, false), UNCACHED_WORD);
        assert_eq!(caches.access(KSEG1, 0x1000, 8, false), UNCACHED_DOUBLEWORD);
        assert_eq!(caches.access(KSEG1, 0x1000, 4, true), UNCACHED_WRITE);
        assert_eq!(
            caches.access(0xFFFF_FFFF_A430_0004, 0x0430_0004, 4, false),
            0
        );
    }

    #[test]
    fn invalidates_and_fills_instruction_lines_on_request() {
        let mut caches = Caches::default();
        caches.fetch(KSEG0, 0x1000);

        assert_eq!(caches.operate(0b10000, KSEG0 + 0x4000, 0x5000), 0);
        assert_eq!(caches.fetch(KSEG0, 0x1000), 0);
        assert_eq!(caches.operate(0b10000, KSEG0, 0x1000), 0);
        assert_eq!(caches.fetch(KSEG0, 0x1000), INSTRUCTION_MISS);
        assert_eq!(caches.operate(0b00000, KSEG0, 0x1000), 0);
        assert_eq!(caches.fetch(KSEG0, 0x1000), INSTRUCTION_MISS);
        assert_eq!(caches.operate(0b01000, KSEG0, 0x1000), 0);
        assert_eq!(caches.operate(0b10100, KSEG0, 0x1000), INSTRUCTION_MISS);
        assert_eq!(caches.fetch(KSEG0, 0x1000), 0);
        assert_eq!(caches.operate(0b11000, KSEG0, 0x1000), 0);
        assert_eq!(caches.fetch(KSEG0, 0x1000), 0);
    }

    #[test]
    fn writes_back_and_invalidates_data_lines_on_request() {
        let mut caches = Caches::default();
        caches.access(KSEG0, 0x1000, 4, true);

        assert_eq!(caches.operate(0b11001, KSEG0, 0x1000), WRITEBACK);
        assert_eq!(caches.operate(0b11001, KSEG0, 0x1000), 0);
        assert_eq!(caches.access(KSEG0, 0x1000, 4, false), 0);
        assert_eq!(caches.operate(0b10001, KSEG0, 0x1000), 0);
        assert_eq!(caches.access(KSEG0, 0x1000, 4, true), DATA_MISS);
        assert_eq!(caches.operate(0b10101, KSEG0 + 0x2000, 0x3000), 0);
        assert_eq!(caches.operate(0b10101, KSEG0, 0x1000), WRITEBACK);
        assert_eq!(caches.access(KSEG0, 0x1000, 4, false), DATA_MISS);
        assert_eq!(caches.operate(0b00001, KSEG0, 0x1000), 0);
        assert_eq!(caches.operate(0b01101, KSEG0, 0x1000), 0);
        assert_eq!(caches.operate(0b01101, KSEG0 + 0x2000, 0x3000), WRITEBACK);
        assert_eq!(caches.operate(0b01101, KSEG0 + 0x2000, 0x3000), 0);
        assert_eq!(caches.operate(0b00001, KSEG0, 0x3000), WRITEBACK);
        assert_eq!(caches.access(KSEG0, 0x1000, 4, true), DATA_MISS);
        assert_eq!(caches.operate(0b01001, KSEG0, 0x1000), 0);
        assert_eq!(caches.access(KSEG0, 0x1000, 4, false), DATA_MISS);
        assert_eq!(caches.operate(0b00101, KSEG0, 0x1000), 0);
        assert_eq!(caches.operate(0b00010, KSEG0, 0x1000), 0);
        assert_eq!(caches.access(KSEG0, 0x1000, 4, false), 0);
    }
}
