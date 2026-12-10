use super::tlb::{ENTRY_HI_MASK, ENTRY_LO_MASK, PAGE_MASK_MASK};

pub const INDEX: usize = 0;
pub const RANDOM: usize = 1;
pub const ENTRY_LO0: usize = 2;
pub const ENTRY_LO1: usize = 3;
pub const CONTEXT: usize = 4;
pub const PAGE_MASK: usize = 5;
pub const WIRED: usize = 6;
pub const BAD_VADDR: usize = 8;
pub const COUNT: usize = 9;
pub const COMPARE: usize = 11;
pub const STATUS: usize = 12;
pub const CAUSE: usize = 13;
pub const EPC: usize = 14;
pub const PRID: usize = 15;
pub const CONFIG: usize = 16;
pub const LLADDR: usize = 17;
pub const ENTRY_HI: usize = 10;
pub const XCONTEXT: usize = 20;
pub const ERROR_EPC: usize = 30;

pub const INDEX_PROBE_FAILURE: u64 = 1 << 31;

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

pub const REGISTERS_OFFSET: usize = std::mem::offset_of!(Cop0, registers);
const INDEX_MASK: u64 = INDEX_PROBE_FAILURE | 0x3F;
const WIRED_MASK: u64 = 0x3F;
const RANDOM_TOP: u64 = 31;
const RANDOM_MASK: u64 = 0x1F;
const CONTEXT_BAD_VPN2: u64 = 0x7F_FFF0;
const CONTEXT_PTE_BASE: u64 = !0x7F_FFFF;
const XCONTEXT_BAD: u64 = 0x1_FFFF_FFF0;
const XCONTEXT_PTE_BASE: u64 = !0x1_FFFF_FFFF;
const VPN2_SHIFT: u32 = 13;
const BAD_VPN2_SHIFT: u32 = 4;
const CONTEXT_VPN2_BITS: u64 = 0x7_FFFF;
const XCONTEXT_VPN2_BITS: u64 = 0x7FF_FFFF;
const REGION_SHIFT: u32 = 62;
const XCONTEXT_REGION_SHIFT: u32 = 31;

const COUNT_WRAP: u64 = 1 << 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cop0 {
    registers: [u64; 32],
    ticks: u64,
    count_origin: u64,
    random_origin: u64,
    timer: u64,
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
        let mut cop0 = Self {
            registers,
            ticks: 0,
            count_origin: 0,
            random_origin: 0,
            timer: 0,
        };
        cop0.schedule_timer();
        cop0
    }

    pub fn read(&self, index: usize) -> u64 {
        match index {
            COUNT => self.count(),
            RANDOM => self.random(),
            _ => self.registers[index],
        }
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
                self.schedule_timer();
            }
            COUNT => {
                self.count_origin = (value & WORD).wrapping_sub(self.ticks / 2);
                self.schedule_timer();
            }
            INDEX => self.registers[INDEX] = value & INDEX_MASK,
            ENTRY_LO0 | ENTRY_LO1 => self.registers[index] = value & ENTRY_LO_MASK,
            PAGE_MASK => self.registers[PAGE_MASK] = value & PAGE_MASK_MASK,
            ENTRY_HI => self.registers[ENTRY_HI] = value & ENTRY_HI_MASK,
            WIRED => {
                self.registers[WIRED] = value & WIRED_MASK;
                self.random_origin = self.ticks;
            }
            CONTEXT => {
                self.registers[CONTEXT] =
                    value & CONTEXT_PTE_BASE | self.registers[CONTEXT] & CONTEXT_BAD_VPN2;
            }
            XCONTEXT => {
                self.registers[XCONTEXT] =
                    value & XCONTEXT_PTE_BASE | self.registers[XCONTEXT] & XCONTEXT_BAD;
            }
            PRID | RANDOM => {}
            _ => self.registers[index] = value,
        }
    }

    pub fn set(&mut self, index: usize, value: u64) {
        self.registers[index] = value;
    }

    #[inline]
    pub fn tick(&mut self) {
        self.ticks += 1;
        if self.ticks == self.timer {
            self.registers[CAUSE] |= CAUSE_TIMER;
            self.schedule_timer();
        }
    }

    pub fn ticks_until_timer(&self) -> u64 {
        self.timer - self.ticks
    }

    pub fn advance(&mut self, ticks: u64) {
        self.ticks += ticks;
        if self.ticks == self.timer {
            self.registers[CAUSE] |= CAUSE_TIMER;
            self.schedule_timer();
        }
    }

    pub fn ticks_to_timer(&self) -> u64 {
        2 * self.timer_distance().saturating_sub(1)
    }

    pub fn skip(&mut self, ticks: u64) {
        self.ticks += ticks;
    }

    fn count(&self) -> u64 {
        self.count_origin.wrapping_add(self.ticks / 2) & WORD
    }

    fn random(&self) -> u64 {
        let span = RANDOM_TOP + 1 - (self.registers[WIRED] & RANDOM_MASK);
        RANDOM_TOP - (self.ticks - self.random_origin) % span
    }

    fn timer_distance(&self) -> u64 {
        self.registers[COMPARE].wrapping_sub(self.count()) & WORD
    }

    fn schedule_timer(&mut self) {
        let distance = match self.timer_distance() {
            0 => COUNT_WRAP,
            distance => distance,
        };
        self.timer = 2 * (self.ticks / 2 + distance);
    }

    pub fn interrupt_pending(&self) -> bool {
        let status = self.registers[STATUS];
        let enabled = status & STATUS_IE != 0 && status & (STATUS_EXL | STATUS_ERL) == 0;
        enabled && self.registers[CAUSE] & status & CAUSE_PENDING != 0
    }

    pub fn record_translation_fault(&mut self, address: u64) {
        let vpn2 = address >> VPN2_SHIFT;
        self.registers[ENTRY_HI] =
            address & ENTRY_HI_MASK & !0x1FFF | self.registers[ENTRY_HI] & 0xFF;
        self.registers[CONTEXT] = self.registers[CONTEXT] & !CONTEXT_BAD_VPN2
            | (vpn2 & CONTEXT_VPN2_BITS) << BAD_VPN2_SHIFT;
        self.registers[XCONTEXT] = self.registers[XCONTEXT] & !XCONTEXT_BAD
            | (address >> REGION_SHIFT) << XCONTEXT_REGION_SHIFT
            | (vpn2 & XCONTEXT_VPN2_BITS) << BAD_VPN2_SHIFT;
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
    fn reschedules_the_timer_when_count_or_compare_is_written() {
        let mut cop0 = Cop0::boot();
        cop0.write(COMPARE, 0x10);
        cop0.tick();
        cop0.write(COUNT, 0x0F);

        assert_eq!(cop0.read(CAUSE) & CAUSE_TIMER, 0);

        cop0.tick();

        assert_eq!(cop0.read(COUNT), 0x10);
        assert_ne!(cop0.read(CAUSE) & CAUSE_TIMER, 0);

        cop0.write(COMPARE, 0x10);
        cop0.tick();
        cop0.tick();

        assert_eq!(cop0.read(CAUSE) & CAUSE_TIMER, 0);
        assert_eq!(cop0.ticks_to_timer(), 2 * (WORD - 1));
    }

    #[test]
    fn advances_several_ticks_up_to_the_timer() {
        let mut cop0 = Cop0::boot();
        cop0.write(COMPARE, 3);

        assert_eq!(cop0.ticks_until_timer(), 6);

        cop0.advance(5);

        assert_eq!(cop0.read(CAUSE) & CAUSE_TIMER, 0);
        assert_eq!(cop0.ticks_until_timer(), 1);

        cop0.advance(1);

        assert_ne!(cop0.read(CAUSE) & CAUSE_TIMER, 0);
        assert_eq!(cop0.read(COUNT), 3);
        assert_eq!(cop0.ticks_until_timer(), 2 * WORD + 2);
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
    fn masks_the_tlb_registers() {
        let mut cop0 = Cop0::boot();

        for index in [
            INDEX, ENTRY_LO0, ENTRY_LO1, PAGE_MASK, ENTRY_HI, CONTEXT, XCONTEXT,
        ] {
            cop0.write(index, u64::MAX);
        }
        cop0.write(RANDOM, 3);

        assert_eq!(cop0.read(INDEX), 0x8000_003F);
        assert_eq!(cop0.read(ENTRY_LO0), 0x3FFF_FFFF);
        assert_eq!(cop0.read(ENTRY_LO1), 0x3FFF_FFFF);
        assert_eq!(cop0.read(PAGE_MASK), 0x01FF_E000);
        assert_eq!(cop0.read(ENTRY_HI), 0xC000_00FF_FFFF_E0FF);
        assert_eq!(cop0.read(CONTEXT), 0xFFFF_FFFF_FF80_0000);
        assert_eq!(cop0.read(XCONTEXT), 0xFFFF_FFFE_0000_0000);
        assert_eq!(cop0.read(RANDOM), 31);
    }

    #[test]
    fn decrements_random_down_to_the_wired_entries() {
        let mut cop0 = Cop0::boot();
        cop0.write(WIRED, 29);

        cop0.tick();
        assert_eq!(cop0.read(RANDOM), 30);
        cop0.tick();
        assert_eq!(cop0.read(RANDOM), 29);
        cop0.tick();
        assert_eq!(cop0.read(RANDOM), 31);

        cop0.write(WIRED, 0x40);
        assert_eq!(cop0.read(WIRED), 0);
        for _ in 0..31 {
            cop0.tick();
        }
        assert_eq!(cop0.read(RANDOM), 0);
        cop0.tick();
        assert_eq!(cop0.read(RANDOM), 31);
    }

    #[test]
    fn records_the_address_that_failed_translation() {
        let mut cop0 = Cop0::boot();
        cop0.write(ENTRY_HI, 0x42);
        cop0.write(CONTEXT, 0x0080_0000);
        cop0.write(XCONTEXT, 0x2_0000_0000);

        cop0.record_translation_fault(0xFFFF_FFFF_C000_6123);

        assert_eq!(cop0.read(ENTRY_HI), 0xC000_00FF_C000_6042);
        assert_eq!(cop0.read(CONTEXT), 0x0080_0000 | 0x60_0030);
        assert_eq!(cop0.read(XCONTEXT), 0x2_0000_0000 | 0x1_FFE0_0030);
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
