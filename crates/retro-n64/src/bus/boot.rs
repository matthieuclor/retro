use super::Bus;
use crate::{Header, physical_address};

const BOOT_CODE: std::ops::Range<usize> = 0x40..0x1000;
const GAME_CODE_START: usize = 0x1000;
const GAME_CODE_SIZE: usize = 0x10_0000;
const RAM_SIZE_ADDRESS: u32 = 0x318;

impl Bus {
    pub fn boot(&mut self, header: &Header) -> u32 {
        self.dmem[BOOT_CODE].copy_from_slice(&self.cartridge[BOOT_CODE]);
        let end = self.cartridge.len().min(GAME_CODE_START + GAME_CODE_SIZE);
        let code = &self.cartridge[GAME_CODE_START..end];
        let destination = physical_address(header.boot_address)
            .map(|address| address as usize)
            .filter(|address| address + code.len() <= self.rdram.len());
        if let Some(destination) = destination {
            self.rdram[destination..destination + code.len()].copy_from_slice(code);
        }
        self.write_u32(RAM_SIZE_ADDRESS, self.rdram.len() as u32);
        header.boot_address
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RamSize, Rom, bus::tests::test_rom};

    #[test]
    fn copies_the_boot_code_and_one_megabyte_of_game_code() {
        let rom = test_rom();
        let mut bus = Bus::new(&rom, RamSize::Expanded);

        let entry = bus.boot(&rom.header);

        assert_eq!(entry, 0x8000_0400);
        assert_eq!(&bus.dmem[BOOT_CODE], &rom.data()[BOOT_CODE]);
        assert_eq!(&bus.rdram[0x400..0x10_0400], &rom.data()[0x1000..0x10_1000]);
        assert_eq!(bus.rdram[0x10_0400], 0);
        assert_eq!(bus.read_u32(0x318), 0x80_0000);
    }

    #[test]
    fn reports_the_base_ram_size() {
        let rom = test_rom();
        let mut bus = Bus::new(&rom, RamSize::Base);

        bus.boot(&rom.header);

        assert_eq!(bus.read_u32(0x318), 0x40_0000);
    }

    #[test]
    fn copies_what_a_small_rom_holds() {
        let mut bytes = test_rom().data()[..0x1800].to_vec();
        bytes[0x08..0x0C].copy_from_slice(&0xA000_2000_u32.to_be_bytes());
        let rom = Rom::parse(&bytes).unwrap();
        let mut bus = Bus::new(&rom, RamSize::Base);

        bus.boot(&rom.header);

        assert_eq!(&bus.rdram[0x2000..0x2800], &bytes[0x1000..0x1800]);
        assert_eq!(bus.rdram[0x2800], 0);
    }

    #[test]
    fn skips_the_copy_for_an_unusable_boot_address() {
        for boot_address in [0x0000_1000_u32, 0x807F_FFF0] {
            let mut bytes = test_rom().data().to_vec();
            bytes[0x08..0x0C].copy_from_slice(&boot_address.to_be_bytes());
            let rom = Rom::parse(&bytes).unwrap();
            let mut bus = Bus::new(&rom, RamSize::Expanded);

            let entry = bus.boot(&rom.header);

            assert_eq!(entry, boot_address);
            assert!(
                bus.rdram[..0x318].iter().all(|&byte| byte == 0),
                "{boot_address:#010X}"
            );
        }
    }
}
