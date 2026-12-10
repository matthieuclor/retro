use super::float::UNIMPLEMENTED;

const LOW_WORD: u64 = 0xFFFF_FFFF;
const ROUNDING: u32 = 3;
const FLAGS_SHIFT: u32 = 2;
const ENABLES_SHIFT: u32 = 7;
const CAUSE_SHIFT: u32 = 12;
const FLAGS: u32 = 0x1F;
const CAUSES: u32 = 0x3F;
const CONDITION: u32 = 1 << 23;
const FLUSH: u32 = 1 << 24;
const WRITE_MASK: u32 = 0x0183_FFFF;

pub const VALUES_OFFSET: usize = std::mem::offset_of!(Registers, values);
pub const CONTROL_OFFSET: usize = std::mem::offset_of!(Registers, control);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registers {
    values: [u64; 32],
    control: u32,
}

impl Registers {
    pub fn read32(&self, index: usize, full: bool) -> u32 {
        if full {
            self.values[index] as u32
        } else {
            (self.values[index & !1] >> (32 * (index & 1))) as u32
        }
    }

    pub fn write32(&mut self, index: usize, value: u32, full: bool) {
        let (slot, shift) = if full {
            (index, 0)
        } else {
            (index & !1, 32 * (index & 1))
        };
        let kept = self.values[slot] & !(LOW_WORD << shift);
        self.values[slot] = kept | (u64::from(value) << shift);
    }

    pub fn read64(&self, index: usize, full: bool) -> u64 {
        self.values[if full { index } else { index & !1 }]
    }

    pub fn write64(&mut self, index: usize, value: u64, full: bool) {
        self.values[if full { index } else { index & !1 }] = value;
    }

    pub fn control(&self) -> u32 {
        self.control
    }

    pub fn rounding(&self) -> u32 {
        self.control & ROUNDING
    }

    pub fn flush(&self) -> bool {
        self.control & FLUSH != 0
    }

    pub fn condition(&self) -> bool {
        self.control & CONDITION != 0
    }

    pub fn set_condition(&mut self, condition: bool) {
        self.control = (self.control & !CONDITION) | if condition { CONDITION } else { 0 };
    }

    pub fn write_control(&mut self, value: u32) -> bool {
        self.control = value & WRITE_MASK;
        self.traps(self.control >> CAUSE_SHIFT & CAUSES)
    }

    pub fn commit(&mut self, cause: u32) -> bool {
        self.control = (self.control & !(CAUSES << CAUSE_SHIFT)) | (cause << CAUSE_SHIFT);
        if self.traps(cause) {
            return true;
        }
        self.control |= (cause & FLAGS) << FLAGS_SHIFT;
        false
    }

    fn traps(&self, cause: u32) -> bool {
        let enables = self.control >> ENABLES_SHIFT & FLAGS;
        cause & (enables | UNIMPLEMENTED) != 0
    }
}

#[cfg(test)]
impl Registers {
    pub fn raw(&self) -> ([u64; 32], u32) {
        (self.values, self.control)
    }

    pub fn set_raw(&mut self, values: [u64; 32], control: u32) {
        self.values = values;
        self.control = control;
    }
}
