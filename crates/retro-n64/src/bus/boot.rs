use super::Bus;
use super::vi::{MPAL_CLOCK, NTSC_CLOCK, PAL_CLOCK};
use crate::{Header, VideoStandard, physical_address};

const BOOT_CODE: std::ops::Range<usize> = 0x40..0x1000;
const GAME_CODE_START: usize = 0x1000;
const GAME_CODE_SIZE: usize = 0x10_0000;
const TV_TYPE_ADDRESS: u32 = 0x300;
const ROM_TYPE_ADDRESS: u32 = 0x304;
const ROM_BASE_ADDRESS: u32 = 0x308;
const RESET_TYPE_ADDRESS: u32 = 0x30C;
const RAM_SIZE_ADDRESS: u32 = 0x318;
const CARTRIDGE: u32 = 0;
const CARTRIDGE_BASE: u32 = 0xB000_0000;
const COLD_RESET: u32 = 0;

impl Bus {
    pub fn boot(&mut self, header: &Header) -> u32 {
        self.dmem[BOOT_CODE].copy_from_slice(&self.cartridge[BOOT_CODE]);
        let end = self.cartridge.len().min(GAME_CODE_START + GAME_CODE_SIZE);
        let code = &self.cartridge[GAME_CODE_START..end];
        let destination = physical_address(header.boot_address)
            .map(|address| address as usize)
            .filter(|address| address + code.len() <= self.rdram.len());
        if let Some(target) =
            destination.and_then(|start| self.rdram.view_mut(start..start + code.len()))
        {
            target.copy_from_slice(code);
        }
        let (tv_type, clock) = match header.video_standard() {
            VideoStandard::Pal => (0, PAL_CLOCK),
            VideoStandard::Ntsc => (1, NTSC_CLOCK),
            VideoStandard::Mpal => (2, MPAL_CLOCK),
        };
        self.vi.set_clock(clock);
        let mut word = [0; 4];
        word.copy_from_slice(&self.cartridge[..4]);
        self.pi.set_domain_1(word);
        self.write_u32(TV_TYPE_ADDRESS, tv_type);
        self.write_u32(ROM_TYPE_ADDRESS, CARTRIDGE);
        self.write_u32(ROM_BASE_ADDRESS, CARTRIDGE_BASE);
        self.write_u32(RESET_TYPE_ADDRESS, COLD_RESET);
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
        assert_eq!(
            &bus.rdram()[0x400..0x10_0400],
            &rom.data()[0x1000..0x10_1000]
        );
        assert_eq!(bus.rdram()[0x10_0400], 0);
        assert_eq!(bus.read_u32(0x318), 0x80_0000);
    }

    #[test]
    fn leaves_the_boot_variables_for_libultra() {
        for (destination, tv_type, clock) in [
            (b'P', 0, PAL_CLOCK),
            (b'E', 1, NTSC_CLOCK),
            (b'B', 2, MPAL_CLOCK),
        ] {
            let mut bytes = test_rom().data().to_vec();
            bytes[0x3E] = destination;
            let rom = Rom::parse(&bytes).unwrap();
            let mut bus = Bus::new(&rom, RamSize::Base);

            bus.boot(&rom.header);

            assert_eq!(bus.read_u32(0x300), tv_type);
            assert_eq!(bus.read_u32(0x304), 0);
            assert_eq!(bus.read_u32(0x308), 0xB000_0000);
            assert_eq!(bus.read_u32(0x30C), 0);
            assert_eq!(bus.vi.clock(), clock);
        }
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

        assert_eq!(&bus.rdram()[0x2000..0x2800], &bytes[0x1000..0x1800]);
        assert_eq!(bus.rdram()[0x2800], 0);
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
                bus.rdram()[..0x300].iter().all(|&byte| byte == 0),
                "{boot_address:#010X}"
            );
        }
    }
}
