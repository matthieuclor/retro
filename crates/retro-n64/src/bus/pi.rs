use super::{Bus, mi};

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
const CLEAR_INTERRUPT: u32 = 1 << 1;
const DOMAIN_MASK: u32 = 0xFF;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pi {
    registers: [u32; 16],
    interrupt: bool,
}

impl Bus {
    pub(super) fn read_pi(&self, index: usize) -> u32 {
        match index {
            RD_LEN | WR_LEN => LENGTH_READBACK,
            STATUS => {
                if self.pi.interrupt {
                    STATUS_INTERRUPT
                } else {
                    0
                }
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
        if to_rdram {
            for offset in 0..length {
                let byte = self.read_u8(cart.wrapping_add(offset));
                if let Some(target) = self.rdram.get_mut((dram + offset) as usize) {
                    *target = byte;
                }
            }
        }
        self.pi.registers[CART_ADDR] = cart.wrapping_add(length);
        self.pi.registers[DRAM_ADDR] = (dram + length + 7) & !7 & DRAM_MASK;
        self.pi.interrupt = true;
        self.mi.raise(mi::PI);
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        RamSize,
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
}
