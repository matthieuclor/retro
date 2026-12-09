use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Instruction(pub u32);

impl Instruction {
    pub fn opcode(self) -> u32 {
        self.0 >> 26
    }

    pub fn rs(self) -> usize {
        ((self.0 >> 21) & 0x1F) as usize
    }

    pub fn rt(self) -> usize {
        ((self.0 >> 16) & 0x1F) as usize
    }

    pub fn rd(self) -> usize {
        ((self.0 >> 11) & 0x1F) as usize
    }

    pub fn sa(self) -> u32 {
        (self.0 >> 6) & 0x1F
    }

    pub fn funct(self) -> u32 {
        self.0 & 0x3F
    }

    pub fn immediate(self) -> u64 {
        u64::from(self.0 & 0xFFFF)
    }

    pub fn signed_immediate(self) -> u64 {
        self.0 as u16 as i16 as i64 as u64
    }

    pub fn target(self) -> u64 {
        u64::from((self.0 & 0x03FF_FFFF) << 2)
    }
}

impl fmt::Debug for Instruction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_every_field() {
        let instruction = Instruction(0x02AA_D9E6);

        assert_eq!(instruction.opcode(), 0);
        assert_eq!(instruction.rs(), 0b10101);
        assert_eq!(instruction.rt(), 0b01010);
        assert_eq!(instruction.rd(), 0b11011);
        assert_eq!(instruction.sa(), 0b00111);
        assert_eq!(instruction.funct(), 0b100110);
        assert_eq!(format!("{instruction:?}"), "02AAD9E6");
    }

    #[test]
    fn extends_immediates_and_targets() {
        let negative = Instruction(0x2401_FFFC);
        let jump = Instruction(0x0C00_0400);

        assert_eq!(negative.opcode(), 9);
        assert_eq!(negative.immediate(), 0xFFFC);
        assert_eq!(negative.signed_immediate(), 0xFFFF_FFFF_FFFF_FFFC);
        assert_eq!(Instruction(0x2401_7FFF).signed_immediate(), 0x7FFF);
        assert_eq!(jump.target(), 0x1000);
    }
}
