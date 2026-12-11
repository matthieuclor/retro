use super::Bus;
use super::vi::{MPAL_CLOCK, NTSC_CLOCK, PAL_CLOCK};
use crate::{Rom, VideoStandard, physical_address};

const BOOT_CODE: std::ops::Range<usize> = 0x40..0x1000;
const PIF_STATUS: std::ops::Range<usize> = 0x24..0x28;
const PIF_STATUS_READY: u32 = 0x3F;
const SEED_SHIFT: u32 = 8;
const RI_SELECT: usize = 3;
const RI_SELECT_INITIALIZED: u32 = 0x14;
const RAM_SIZE_ADDRESS: u32 = 0x318;
const X105_RAM_SIZE_ADDRESS: u32 = 0x3F0;
const GAME_CODE: std::ops::Range<usize> = 0x1000..0x10_1000;
const TV_TYPE_ADDRESS: u32 = 0x300;
const ROM_BASE_ADDRESS: u32 = 0x308;
const CARTRIDGE_BASE: u32 = 0xB000_0000;
const CIC_ID_ADDRESS: u32 = 0x310;
const X105_CIC_ID: u32 = 6105;
const X105_IPL3_WORD_ADDRESS: u32 = 0x2E8;
const X105_IPL3_WORD: u32 = 0xC86E_2000;
const X105_TRACE_SOURCE: usize = 0x738;
const X105_TRACE_DRAM: usize = 0x2F_B1F0;
const X105_TRACE_ROWS: usize = 24;
const X105_TRACE_ROW: usize = 8;
const X105_TRACE_STRIDE: usize = 0xFF0;

impl Bus {
    pub fn boot(&mut self, rom: &Rom) {
        self.dmem[BOOT_CODE].copy_from_slice(&self.cartridge[BOOT_CODE]);
        self.vi.set_clock(match rom.header.video_standard() {
            VideoStandard::Pal => PAL_CLOCK,
            VideoStandard::Ntsc => NTSC_CLOCK,
            VideoStandard::Mpal => MPAL_CLOCK,
        });
        let mut word = [0; 4];
        word.copy_from_slice(&self.cartridge[..4]);
        self.pi.set_domain_1(word);
        let status = u32::from(rom.cic_seed()) << SEED_SHIFT | PIF_STATUS_READY;
        self.pif.ram[PIF_STATUS].copy_from_slice(&status.to_be_bytes());
        self.registers.ri[RI_SELECT] = RI_SELECT_INITIALIZED;
        let size = self.rdram.len() as u32;
        self.write_u32(RAM_SIZE_ADDRESS, size);
        self.write_u32(X105_RAM_SIZE_ADDRESS, size);
    }

    pub fn load_game_code(&mut self, rom: &Rom) -> u32 {
        let entry = rom.header.boot_address;
        let end = self.cartridge.len().min(GAME_CODE.end);
        let code = &self.cartridge[GAME_CODE.start.min(end)..end];
        let start = physical_address(entry).map_or(usize::MAX, |address| address as usize);
        if let Some(target) = self.rdram.view_mut(start..start.saturating_add(code.len())) {
            target.copy_from_slice(code);
        }
        self.write_u32(TV_TYPE_ADDRESS, rom.header.video_standard().tv_type());
        self.write_u32(ROM_BASE_ADDRESS, CARTRIDGE_BASE);
        self.write_u32(CIC_ID_ADDRESS, X105_CIC_ID);
        self.write_u32(X105_IPL3_WORD_ADDRESS, X105_IPL3_WORD);
        self.leave_x105_traces();
        entry
    }

    fn leave_x105_traces(&mut self) {
        for row in 0..X105_TRACE_ROWS {
            let source = X105_TRACE_SOURCE + row * X105_TRACE_ROW;
            let target = X105_TRACE_DRAM + row * X105_TRACE_STRIDE;
            let mut bytes = [0; X105_TRACE_ROW];
            bytes.copy_from_slice(&self.cartridge[source..source + X105_TRACE_ROW]);
            self.rdram.store(target, bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RamSize,
        bus::{Interface, tests::test_rom},
    };

    #[test]
    fn copies_the_boot_code_into_dmem_like_the_pif() {
        let rom = test_rom();
        let mut bus = Bus::new(&rom, RamSize::Expanded);

        bus.boot(&rom);

        assert_eq!(&bus.dmem[BOOT_CODE], &rom.data()[BOOT_CODE]);
        assert!(bus.rdram()[0x400..0x10_0400].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn leaves_the_cic_seed_in_pif_ram_for_the_ipl3() {
        let rom = test_rom();
        let mut bus = Bus::new(&rom, RamSize::Base);

        bus.boot(&rom);

        assert_eq!(bus.pif.ram[PIF_STATUS], [0, 0, 0x3F, 0x3F]);
        assert_eq!(bus.register(Interface::Ri, RI_SELECT), 0x14);
    }

    #[test]
    fn reports_the_ram_size_where_the_skipped_rdram_init_would() {
        for (ram, size) in [(RamSize::Base, 0x40_0000), (RamSize::Expanded, 0x80_0000)] {
            let rom = test_rom();
            let mut bus = Bus::new(&rom, ram);

            bus.boot(&rom);

            assert_eq!(bus.read_u32(0x318), size);
            assert_eq!(bus.read_u32(0x3F0), size);
        }
    }

    #[test]
    fn clocks_the_video_interface_for_the_region() {
        for (destination, clock) in [(b'P', PAL_CLOCK), (b'E', NTSC_CLOCK), (b'B', MPAL_CLOCK)] {
            let mut bytes = test_rom().data().to_vec();
            bytes[0x3E] = destination;
            let rom = Rom::parse(&bytes).unwrap();
            let mut bus = Bus::new(&rom, RamSize::Base);

            bus.boot(&rom);

            assert_eq!(bus.vi.clock(), clock);
        }
    }

    #[test]
    fn loads_the_game_code_in_place_of_an_encrypted_ipl3() {
        let rom = test_rom();
        let mut bus = Bus::new(&rom, RamSize::Expanded);

        assert_eq!(bus.load_game_code(&rom), 0x8000_0400);

        assert_eq!(
            &bus.rdram()[0x400..0x10_0400],
            &rom.data()[0x1000..0x10_1000]
        );
        assert_eq!(bus.rdram()[0x10_0400], 0);
        assert_eq!(bus.read_u32(TV_TYPE_ADDRESS), 1);
        assert_eq!(bus.read_u32(ROM_BASE_ADDRESS), 0xB000_0000);
        assert_eq!(bus.read_u32(CIC_ID_ADDRESS), 6105);
        assert_eq!(bus.read_u32(X105_IPL3_WORD_ADDRESS), 0xC86E_2000);
    }

    #[test]
    fn leaves_the_boot_code_rows_where_the_x105_ipl3_scatters_them() {
        let rom = test_rom();
        let mut bus = Bus::new(&rom, RamSize::Expanded);

        bus.load_game_code(&rom);

        for row in 0..24 {
            let target = 0x2F_B1F0 + row * 0xFF0;
            let source = 0x738 + row * 8;
            assert_eq!(
                &bus.rdram()[target..target + 8],
                &rom.data()[source..source + 8]
            );
        }
        assert_eq!(bus.rdram()[0x2F_B1F0 + 8], 0);
    }

    #[test]
    fn loads_no_game_code_outside_rdram() {
        let mut bytes = test_rom().data().to_vec();
        bytes[0x08..0x0C].copy_from_slice(&0x0000_0400_u32.to_be_bytes());
        let rom = Rom::parse(&bytes[..0x1800]).unwrap();
        let mut bus = Bus::new(&rom, RamSize::Base);

        assert_eq!(bus.load_game_code(&rom), 0x400);

        assert!(bus.rdram()[0x400..0xC00].iter().all(|&byte| byte == 0));
    }
}
