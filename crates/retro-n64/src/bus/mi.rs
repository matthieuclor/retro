pub const SP: u32 = 1;
pub const SI: u32 = 1 << 1;
pub const AI: u32 = 1 << 2;
pub const VI: u32 = 1 << 3;
pub const PI: u32 = 1 << 4;
pub const DP: u32 = 1 << 5;

const VERSION: u32 = 0x0202_0102;
const REPEAT_COUNT: u32 = 0x7F;
const REPEAT: u32 = 1 << 7;
const EBUS: u32 = 1 << 8;
const UPPER: u32 = 1 << 9;
const CLEAR_DP: u32 = 1 << 11;
const SOURCES: u32 = 6;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mi {
    mode: u32,
    interrupt: u32,
    mask: u32,
}

impl Mi {
    pub fn read(&self, index: usize) -> u32 {
        match index {
            0 => self.mode,
            1 => VERSION,
            2 => self.interrupt,
            _ => self.mask,
        }
    }

    pub fn write(&mut self, index: usize, value: u32) {
        match index {
            0 => self.write_mode(value),
            3 => self.write_mask(value),
            _ => {}
        }
    }

    pub fn raise(&mut self, source: u32) {
        self.interrupt |= source;
    }

    pub fn clear(&mut self, source: u32) {
        self.interrupt &= !source;
    }

    pub fn pending(&self) -> bool {
        self.interrupt & self.mask != 0
    }

    fn write_mode(&mut self, value: u32) {
        let mut mode = (self.mode & !REPEAT_COUNT) | (value & REPEAT_COUNT);
        mode = toggle(mode, REPEAT, value & (1 << 7) != 0, value & (1 << 8) != 0);
        mode = toggle(mode, EBUS, value & (1 << 9) != 0, value & (1 << 10) != 0);
        mode = toggle(mode, UPPER, value & (1 << 12) != 0, value & (1 << 13) != 0);
        self.mode = mode;
        if value & CLEAR_DP != 0 {
            self.clear(DP);
        }
    }

    fn write_mask(&mut self, value: u32) {
        for source in 0..SOURCES {
            let clear = value & (1 << (source * 2)) != 0;
            let set = value & (1 << (source * 2 + 1)) != 0;
            self.mask = toggle(self.mask, 1 << source, clear, set);
        }
    }
}

fn toggle(state: u32, bit: u32, clear: bool, set: bool) -> u32 {
    match (clear, set) {
        (false, true) => state | bit,
        (true, false) => state & !bit,
        _ => state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_version_of_the_console() {
        assert_eq!(Mi::default().read(1), 0x0202_0102);
    }

    #[test]
    fn sets_and_clears_mask_bits_in_pairs() {
        let mut mi = Mi::default();

        mi.write(3, 0b10_10_10_10_10_10);
        assert_eq!(mi.read(3), 0b11_1111);

        mi.write(3, 0b00_00_00_00_01_01);
        assert_eq!(mi.read(3), 0b11_1100);

        mi.write(3, 0b11_00_00_00_00_00);
        assert_eq!(mi.read(3), 0b11_1100);
    }

    #[test]
    fn signals_only_unmasked_interrupts() {
        let mut mi = Mi::default();

        mi.raise(VI);
        assert_eq!(mi.read(2), VI);
        assert!(!mi.pending());

        mi.write(3, 1 << 7);
        assert!(mi.pending());

        mi.clear(VI);
        assert!(!mi.pending());
    }

    #[test]
    fn writes_the_mode_and_clears_the_dp_interrupt() {
        let mut mi = Mi::default();
        mi.raise(DP | SP);

        mi.write(0, 0x25 | (1 << 8) | (1 << 10) | (1 << 13) | CLEAR_DP);
        assert_eq!(mi.read(0), 0x25 | REPEAT | EBUS | UPPER);
        assert_eq!(mi.read(2), SP);

        mi.write(0, (1 << 7) | (1 << 9) | (1 << 12));
        assert_eq!(mi.read(0), 0);

        mi.write(2, 0xFFFF);
        assert_eq!(mi.read(2), SP);
    }
}
