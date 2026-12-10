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
        for offset in 0..length {
            let address = cart.wrapping_add(offset);
            if to_rdram {
                let byte = self.read_u8(address);
                if let Some(target) = self.rdram.get_mut((dram + offset) as usize) {
                    *target = byte;
                }
            } else if let (Target::CartridgeSave(_), Some(&byte)) =
                (decode(address), self.rdram.get((dram + offset) as usize))
            {
                self.write_u8(address, byte);
            }
        }
        if to_rdram {
            self.touch(dram as usize, length as usize);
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
