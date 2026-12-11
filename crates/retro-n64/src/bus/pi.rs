use super::{
    Bus,
    map::{Target, decode},
    mi,
};

const DRAM_ADDR: usize = 0;
const CART_ADDR: usize = 1;
const RD_LEN: usize = 2;
const WR_LEN: usize = 3;
const STATUS: usize = 4;

const DRAM_MASK: u32 = 0x00FF_FFFE;
const CART_MASK: u32 = 0xFFFF_FFFE;
const LENGTH_MASK: u32 = 0x00FF_FFFF;
const LENGTH_READBACK: u32 = 0x7F;
const STATUS_INTERRUPT: u32 = 1 << 3;
const STATUS_BUSY: u32 = 0b11;
const STATUS_IO_BUSY: u32 = 0b10;
const WORD: u32 = 4;
const CLEAR_INTERRUPT: u32 = 1 << 1;
const RESET: u32 = 1;
const DOMAIN_MASK: u32 = 0xFF;
const DOMAIN_1: usize = 5;
const DOMAIN_2: usize = 9;
const LATENCY: usize = 0;
const PULSE: usize = 1;
const PAGE: usize = 2;
const RELEASE: usize = 3;
const PAGE_MASK: u32 = 0xF;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pi {
    registers: [u32; 16],
    interrupt: bool,
    remaining: u64,
    io: u64,
    latch: u32,
}

impl Pi {
    pub(super) fn set_domain_1(&mut self, header: [u8; 4]) {
        let [_, page, pulse, latency] = header;
        let base = DOMAIN_1;
        self.registers[base + LATENCY] = u32::from(latency);
        self.registers[base + PULSE] = u32::from(pulse);
        self.registers[base + PAGE] = u32::from(page) & PAGE_MASK;
        self.registers[base + RELEASE] = u32::from(page >> 4);
    }

    pub(super) fn latched(&self) -> Option<[u8; 4]> {
        (self.io > 0).then(|| self.latch.to_be_bytes())
    }

    pub(super) fn latch(&mut self, address: u32, word: u32) {
        self.latch = word;
        self.io = self.duration(address, WORD);
    }

    fn duration(&self, cart: u32, length: u32) -> u64 {
        let domain = match cart >> 24 {
            0x05 | 0x08..=0x0F => DOMAIN_2,
            _ => DOMAIN_1,
        };
        let setting = |index: usize| u64::from(self.registers[domain + index]);
        let page = 1u64 << ((setting(PAGE) & u64::from(PAGE_MASK)) + 2);
        let half_word = setting(PULSE) + setting(RELEASE) + 2;
        let (mut address, end) = (u64::from(cart), u64::from(cart) + u64::from(length));
        let mut cycles = 0;
        while address < end {
            let next = ((address / page + 1) * page).min(end);
            cycles += setting(LATENCY) + 1 + (next - address).div_ceil(2) * half_word;
            address = next;
        }
        cycles * 3 / 2
    }
}

impl Bus {
    pub(super) fn read_pi(&self, index: usize) -> u32 {
        match index {
            RD_LEN | WR_LEN => LENGTH_READBACK,
            STATUS => {
                let interrupt = if self.pi.interrupt {
                    STATUS_INTERRUPT
                } else {
                    0
                };
                let busy = if self.pi.remaining > 0 {
                    STATUS_BUSY
                } else {
                    0
                };
                let io = if self.pi.io > 0 { STATUS_IO_BUSY } else { 0 };
                interrupt | busy | io
            }
            _ => self.pi.registers[index],
        }
    }

    pub(super) fn write_pi(&mut self, index: usize, value: u32) {
        match index {
            DRAM_ADDR => self.pi.registers[DRAM_ADDR] = value & DRAM_MASK,
            CART_ADDR => self.pi.registers[CART_ADDR] = value & CART_MASK,
            RD_LEN => self.pi_dma(value, false),
            WR_LEN => self.pi_dma(value, true),
            STATUS => {
                if value & RESET != 0 {
                    self.pi.remaining = 0;
                }
                if value & CLEAR_INTERRUPT != 0 {
                    self.pi.interrupt = false;
                    self.mi.clear(mi::PI);
                }
            }
            _ => self.pi.registers[index] = value & DOMAIN_MASK,
        }
    }

    fn pi_dma(&mut self, length: u32, to_rdram: bool) {
        let length = ((length & LENGTH_MASK) + 2) & !1;
        let dram = self.pi.registers[DRAM_ADDR];
        let cart = self.pi.registers[CART_ADDR];
        for offset in 0..length {
            let address = cart.wrapping_add(offset);
            if to_rdram {
                let byte = self.read_u8(address);
                self.rdram.store((dram + offset) as usize, [byte]);
            } else if let (Target::CartridgeSave(_), Some([byte])) =
                (decode(address), self.rdram.load((dram + offset) as usize))
            {
                self.write_u8(address, byte);
            }
        }
        if to_rdram {
            self.touch(dram as usize, length as usize);
        }
        self.pi.registers[CART_ADDR] = cart.wrapping_add(length);
        self.pi.registers[DRAM_ADDR] = (dram + length + 7) & !7 & DRAM_MASK;
        self.sync();
        self.pi.remaining = self.pi.duration(cart, length);
        self.next_event = self.next_event.min(self.pi.remaining);
    }

    pub(super) fn pi_tick(&mut self, cycles: u64) {
        self.pi.io = self.pi.io.saturating_sub(cycles);
        if self.pi.remaining == 0 {
            return;
        }
        self.pi.remaining = self.pi.remaining.saturating_sub(cycles);
        if self.pi.remaining == 0 {
            self.pi.interrupt = true;
            self.mi.raise(mi::PI);
        }
    }

    pub(super) fn pi_cycles_to_completion(&self) -> u64 {
        match self.pi.remaining {
            0 => u64::MAX,
            remaining => remaining,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        RamSize, Save, SaveType,
        bus::{Bus, Interface, tests::test_rom},
    };

    const PI: u32 = 0x0460_0000;

    fn bus() -> Bus {
        Bus::new(&test_rom(), RamSize::Base)
    }

    #[test]
    fn copies_the_cartridge_into_rdram() {
        let mut bus = bus();

        bus.write_u32(PI, 0x0000_2000);
        bus.write_u32(PI + 4, 0x1000_1000);
        bus.write_u32(PI + 0x0C, 0x0F);

        for offset in (0..0x10).step_by(4) {
            assert_eq!(
                bus.read_u32(0x2000 + offset),
                bus.read_u32(0x1000_1000 + offset)
            );
        }
        assert_eq!(bus.read_u32(0x2010), 0);
        assert_eq!(bus.read_u32(PI), 0x2010);
        assert_eq!(bus.read_u32(PI + 4), 0x1000_1010);
    }

    #[test]
    fn rounds_odd_lengths_and_realigns_the_rdram_address() {
        let mut bus = bus();

        bus.write_u32(PI, 0x0000_2000);
        bus.write_u32(PI + 4, 0x1000_1000);
        bus.write_u32(PI + 0x0C, 0x02);

        assert_eq!(bus.read_u8(0x2003), bus.read_u8(0x1000_1003));
        assert_eq!(bus.read_u8(0x2004), 0);
        assert_eq!(bus.read_u32(PI), 0x2008);
        assert_eq!(bus.read_u32(PI + 4), 0x1000_1004);
    }

    #[test]
    fn signals_the_end_of_a_transfer_until_cleared() {
        let mut bus = bus();

        bus.write_u32(PI + 0x08, 0x0F);

        assert_eq!(bus.read_u32(PI + 0x10), 0b11);
        assert_eq!(bus.register(Interface::Mi, 2), 0);
        assert_eq!(bus.cycles_to_next_event(), 30);
        bus.tick(29);
        assert_eq!(bus.read_u32(PI + 0x10), 0b11);
        bus.tick(1);
        assert_eq!(bus.read_u32(PI + 0x10), 1 << 3);
        assert_eq!(bus.register(Interface::Mi, 2), 1 << 4);
        assert_eq!(bus.read_u32(PI + 0x08), 0x7F);
        assert_eq!(bus.read_u32(PI + 0x0C), 0x7F);

        bus.write_u32(PI + 0x10, 1);
        assert_eq!(bus.read_u32(PI + 0x10), 1 << 3);

        bus.write_u32(PI + 0x10, 1 << 1);
        assert_eq!(bus.read_u32(PI + 0x10), 0);
        assert_eq!(bus.register(Interface::Mi, 2), 0);
    }

    #[test]
    fn times_transfers_with_the_domain_settings_of_the_header() {
        let rom = test_rom();
        let mut bus = Bus::new(&rom, RamSize::Base);
        bus.boot(&rom);

        let settings = [0x14, 0x18, 0x1C, 0x20].map(|offset| bus.read_u32(PI + offset));
        bus.write_u32(PI + 4, 0x1000_1000);
        bus.write_u32(PI + 0x0C, 0x0F);
        let page = bus.cycles_to_next_event();
        bus.tick(page);
        bus.write_u32(PI + 4, 0x1000_11FC);
        bus.write_u32(PI + 0x0C, 0x07);

        assert_eq!(settings, [0x40, 0x12, 0x07, 0x03]);
        assert_eq!(page, 373);
        assert_eq!(bus.cycles_to_next_event(), 333);
    }

    #[test]
    fn times_save_transfers_with_the_second_domain() {
        let mut bus = bus();
        bus.set_save(Some(Save::new(SaveType::Sram32K)));
        for (offset, value) in [(0x24, 5), (0x28, 0x0C), (0x2C, 0x0D), (0x30, 2)] {
            bus.write_u32(PI + offset, value);
        }

        bus.write_u32(PI + 4, 0x0800_0000);
        bus.write_u32(PI + 0x0C, 0x07);

        assert_eq!(bus.cycles_to_next_event(), 105);
    }

    #[test]
    fn stops_a_transfer_on_reset() {
        let mut bus = bus();

        bus.write_u32(PI + 0x0C, 0x0F);
        bus.write_u32(PI + 0x10, 1);
        bus.tick(100);

        assert_eq!(bus.read_u32(PI + 0x10), 0);
        assert_eq!(bus.register(Interface::Mi, 2), 0);
    }

    #[test]
    fn masks_addresses_and_domain_settings() {
        let mut bus = bus();

        bus.write_u32(PI, 0xFFFF_FFFF);
        bus.write_u32(PI + 4, 0xFFFF_FFFF);
        bus.write_u32(PI + 0x14, 0x1234);

        assert_eq!(bus.read_u32(PI), 0x00FF_FFFE);
        assert_eq!(bus.read_u32(PI + 4), 0xFFFF_FFFE);
        assert_eq!(bus.read_u32(PI + 0x14), 0x34);
    }

    #[test]
    fn ignores_bytes_past_the_end_of_rdram() {
        let mut bus = bus();

        bus.write_u32(PI, 0x003F_FFF8);
        bus.write_u32(PI + 4, 0x1000_1000);
        bus.write_u32(PI + 0x0C, 0x0F);

        assert_eq!(bus.read_u32(0x003F_FFFC), bus.read_u32(0x1000_1004));
        assert_eq!(bus.read_u32(PI), 0x0040_0008);
    }

    #[test]
    fn copies_rdram_into_the_cartridge_sram_and_back() {
        let mut bus = bus();
        bus.set_save(Some(Save::new(SaveType::Sram32K)));
        bus.write_u64(0x3000, 0x0102_0304_0506_0708);

        bus.write_u32(PI, 0x3000);
        bus.write_u32(PI + 4, 0x0800_0100);
        bus.write_u32(PI + 0x08, 0x07);

        assert_eq!(
            &bus.save().unwrap().data()[0x100..0x108],
            &[1, 2, 3, 4, 5, 6, 7, 8]
        );
        assert_eq!(bus.read_u32(0x0800_0104), 0x0506_0708);

        bus.write_u32(PI, 0x4000);
        bus.write_u32(PI + 4, 0x0800_0100);
        bus.write_u32(PI + 0x0C, 0x07);

        assert_eq!(bus.read_u64(0x4000), 0x0102_0304_0506_0708);
    }

    #[test]
    fn programs_the_flash_from_a_dma_page() {
        let mut bus = bus();
        bus.set_save(Some(Save::new(SaveType::Flash)));
        bus.write_u32(0x3000, 0xCAFE_F00D);

        bus.write_u32(0x0801_0000, 0xB400_0000);
        bus.write_u32(PI, 0x3000);
        bus.write_u32(PI + 4, 0x0800_0000);
        bus.write_u32(PI + 0x08, 0x7F);
        bus.write_u32(0x0801_0000, 0xA500_0003);
        bus.write_u32(0x0801_0000, 0xF000_0000);

        assert_eq!(bus.read_u32(0x0800_0180), 0xCAFE_F00D);
        bus.write_u32(0x0801_0000, 0xD200_0000);
        assert_eq!(bus.read_u32(0x0800_0000), 0x0084_0084);
    }

    #[test]
    fn reads_zero_and_ignores_writes_without_cartridge_save() {
        let mut bus = bus();
        bus.write_u32(0x3000, 0x1234_5678);

        bus.write_u16(0x0800_0000, 0x1111);
        bus.write_u32(PI, 0x3000);
        bus.write_u32(PI + 4, 0x1000_0000);
        bus.write_u32(PI + 0x08, 0x03);

        assert_eq!(bus.read_u32(0x0800_0000), 0);
        assert_eq!(bus.read_u32(0x1000_0000), 0x8037_1240);
    }

    #[test]
    fn writes_sram_with_narrow_cpu_stores() {
        let mut bus = bus();
        bus.set_save(Some(Save::new(SaveType::Sram32K)));

        bus.write_u16(0x0800_0002, 0xABCD);

        assert_eq!(bus.read_u32(0x0800_0000), 0xFFFF_ABCD);
    }
}
