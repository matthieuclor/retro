pub const BAD_VADDR: usize = 8;
pub const COUNT: usize = 9;
pub const COMPARE: usize = 11;
pub const STATUS: usize = 12;
pub const CAUSE: usize = 13;
pub const EPC: usize = 14;
pub const PRID: usize = 15;
pub const CONFIG: usize = 16;
pub const LLADDR: usize = 17;
pub const ERROR_EPC: usize = 30;

pub const STATUS_IE: u64 = 1;
pub const STATUS_EXL: u64 = 1 << 1;
pub const STATUS_ERL: u64 = 1 << 2;
pub const STATUS_BEV: u64 = 1 << 22;
pub const STATUS_FULL_FLOAT: u64 = 1 << 26;
pub const STATUS_COP1: u64 = 1 << 29;

pub const CAUSE_RCP: u64 = 1 << 10;
pub const CAUSE_TIMER: u64 = 1 << 15;
pub const CAUSE_BRANCH_DELAY: u64 = 1 << 31;
const CAUSE_SOFTWARE: u64 = 0x300;
const CAUSE_PENDING: u64 = 0xFF00;
const CAUSE_EXCEPTION: u64 = 0x7C;
const CAUSE_COPROCESSOR: u64 = 0x3000_0000;
const WORD: u64 = 0xFFFF_FFFF;
const VR4300_PRID: u64 = 0x0B22;
const BOOT_STATUS: u64 = 0x2410_00E0;
const BOOT_CONFIG: u64 = 0x7006_E463;
const BOOT_CAUSE: u64 = 0x3000_0000;
const BOOT_EXCEPTION_PC: u64 = u64::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cop0 {
    registers: [u64; 32],
    half_cycle: bool,
}

impl Cop0 {
    pub fn boot() -> Self {
        let mut registers = [0; 32];
        registers[STATUS] = BOOT_STATUS;
        registers[CONFIG] = BOOT_CONFIG;
        registers[CAUSE] = BOOT_CAUSE;
        registers[EPC] = BOOT_EXCEPTION_PC;
        registers[ERROR_EPC] = BOOT_EXCEPTION_PC;
        registers[PRID] = VR4300_PRID;
        Self {
            registers,
            half_cycle: false,
        }
    }

    pub fn read(&self, index: usize) -> u64 {
        self.registers[index]
    }

    pub fn write(&mut self, index: usize, value: u64) {
        match index {
            CAUSE => {
                self.registers[CAUSE] =
                    (self.registers[CAUSE] & !CAUSE_SOFTWARE) | (value & CAUSE_SOFTWARE);
            }
            COMPARE => {
                self.registers[COMPARE] = value & WORD;
                self.registers[CAUSE] &= !CAUSE_TIMER;
            }
            COUNT => self.registers[COUNT] = value & WORD,
            PRID => {}
            _ => self.registers[index] = value,
        }
    }

    pub fn set(&mut self, index: usize, value: u64) {
        self.registers[index] = value;
    }

    pub fn tick(&mut self) {
        self.half_cycle = !self.half_cycle;
        if self.half_cycle {
            return;
        }
        self.registers[COUNT] = (self.registers[COUNT] + 1) & WORD;
        if self.registers[COUNT] == self.registers[COMPARE] {
            self.registers[CAUSE] |= CAUSE_TIMER;
        }
    }

    pub fn interrupt_pending(&self) -> bool {
        let status = self.registers[STATUS];
        let enabled = status & STATUS_IE != 0 && status & (STATUS_EXL | STATUS_ERL) == 0;
        enabled && self.registers[CAUSE] & status & CAUSE_PENDING != 0
    }

    pub fn record_exception(&mut self, code: u64, coprocessor: u8) {
        self.registers[CAUSE] = (self.registers[CAUSE] & !(CAUSE_EXCEPTION | CAUSE_COPROCESSOR))
            | (code << 2)
            | (u64::from(coprocessor) << 28);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boots_with_the_registers_left_by_the_boot_code() {
        let cop0 = Cop0::boot();

        assert_eq!(cop0.read(STATUS), 0x2410_00E0);
        assert_eq!(cop0.read(CONFIG), 0x7006_E463);
        assert_eq!(cop0.read(CAUSE), 0x3000_0000);
        assert_eq!(cop0.read(EPC), u64::MAX);
        assert_eq!(cop0.read(ERROR_EPC), u64::MAX);
        assert_eq!(cop0.read(PRID), 0x0B22);
    }

    #[test]
    fn protects_read_only_and_masked_registers() {
        let mut cop0 = Cop0::boot();

        cop0.write(PRID, 0);
        cop0.write(CAUSE, 0xFFFF_FFFF);
        cop0.write(COUNT, 0x1_2345_6789);
        cop0.write(EPC, 0xFFFF_FFFF_8000_0000);

        assert_eq!(cop0.read(PRID), 0x0B22);
        assert_eq!(cop0.read(CAUSE), 0x3000_0300);
        assert_eq!(cop0.read(COUNT), 0x2345_6789);
        assert_eq!(cop0.read(EPC), 0xFFFF_FFFF_8000_0000);
    }

    #[test]
    fn counts_every_other_cycle_and_raises_the_timer() {
        let mut cop0 = Cop0::boot();
        cop0.write(COMPARE, 2);

        cop0.tick();
        assert_eq!(cop0.read(COUNT), 0);
        cop0.tick();
        assert_eq!(cop0.read(COUNT), 1);
        cop0.tick();
        cop0.tick();

        assert_eq!(cop0.read(COUNT), 2);
        assert_ne!(cop0.read(CAUSE) & CAUSE_TIMER, 0);

        cop0.write(COMPARE, 10);

        assert_eq!(cop0.read(CAUSE) & CAUSE_TIMER, 0);
    }

    #[test]
    fn reports_pending_interrupts_only_when_enabled() {
        let mut cop0 = Cop0::boot();
        cop0.set(CAUSE, CAUSE_TIMER);

        for (status, pending) in [
            (0, false),
            (STATUS_IE, false),
            (STATUS_IE | CAUSE_TIMER, true),
            (STATUS_IE | STATUS_EXL | CAUSE_TIMER, false),
            (STATUS_IE | STATUS_ERL | CAUSE_TIMER, false),
        ] {
            cop0.set(STATUS, status);

            assert_eq!(cop0.interrupt_pending(), pending, "{status:#X}");
        }
    }

    #[test]
    fn records_the_exception_code_and_coprocessor() {
        let mut cop0 = Cop0::boot();
        cop0.set(CAUSE, 0x8000_00FF | CAUSE_TIMER);

        cop0.record_exception(11, 1);

        assert_eq!(
            cop0.read(CAUSE),
            0x9000_0000 | CAUSE_TIMER | 0x83 | (11 << 2)
        );
    }
}
