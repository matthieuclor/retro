use super::{Bus, mi};

const START: usize = 0;
const END: usize = 1;
const CURRENT: usize = 2;
const STATUS: usize = 3;

const ADDRESS_MASK: u32 = 0x00FF_FFF8;
const DMEM_MASK: u32 = 0xFF8;
const XBUS: u32 = 1;
const FREEZE: u32 = 1 << 1;
const FLUSH: u32 = 1 << 2;
const BUFFER_READY: u32 = 1 << 7;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dp {
    start: u32,
    end: u32,
    current: u32,
    status: u32,
}

impl Bus {
    pub(super) fn read_dp(&self, index: usize) -> u32 {
        match index {
            START => self.dp.start,
            END => self.dp.end,
            CURRENT => self.dp.current,
            STATUS => self.dp.status | BUFFER_READY,
            _ => 0,
        }
    }

    pub(super) fn write_dp(&mut self, index: usize, value: u32) {
        match index {
            START => {
                self.dp.start = value & ADDRESS_MASK;
                self.dp.current = self.dp.start;
            }
            END => {
                self.dp.end = value & ADDRESS_MASK;
                self.run_commands();
            }
            STATUS => {
                let mut status = self.dp.status;
                for (position, bit) in [XBUS, FREEZE, FLUSH].into_iter().enumerate() {
                    let clear = value & (1 << (position * 2)) != 0;
                    let set = value & (1 << (position * 2 + 1)) != 0;
                    status = match (clear, set) {
                        (true, false) => status & !bit,
                        (false, true) => status | bit,
                        _ => status,
                    };
                }
                self.dp.status = status;
            }
            _ => {}
        }
    }

    fn run_commands(&mut self) {
        while self.dp.current < self.dp.end {
            let address = self.dp.current;
            let word = if self.dp.status & XBUS != 0 {
                let offset = (address & DMEM_MASK) as usize;
                u64::from_be_bytes(self.dmem[offset..offset + 8].try_into().unwrap())
            } else {
                self.rdram
                    .load(address as usize)
                    .map_or(0, u64::from_be_bytes)
            };
            self.dp.current += 8;
            if let Some(effects) = self.footprint.push(word) {
                self.rdram.issue(&effects);
                for range in effects.writes.iter().flatten() {
                    self.touch(range.start, range.len());
                }
                if effects.sync {
                    self.mi.raise(mi::DP);
                }
            }
            match &mut self.rdp {
                Some(rdp) => {
                    if rdp.push(word, self.rdram.cells()) {
                        self.rdram.complete();
                    }
                }
                None => self.rdram.queue(word),
            }
        }
        self.rdram.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RamSize,
        bus::{Interface, tests::test_rom},
    };

    const DP: u32 = 0x0410_0000;
    const COMMANDS: [u64; 6] = [
        0x2D00_0000_0050_0050,
        0x2F30_0000_0000_0000,
        0x3F10_0003_0000_0000,
        0x3700_0000_AABB_CCDD,
        0x3600_C000_0000_0000,
        0x2900_0000_0000_0000,
    ];

    fn bus() -> Bus {
        Bus::new(&test_rom(), RamSize::Base)
    }

    fn load(bus: &mut Bus, base: u32) {
        for (index, word) in COMMANDS.iter().enumerate() {
            bus.write_u64(base + index as u32 * 8, *word);
        }
    }

    #[test]
    fn runs_commands_from_rdram_and_raises_the_dp_interrupt() {
        let mut bus = bus();
        load(&mut bus, 0x1000);

        bus.write_u32(DP, 0x8000_1000);
        bus.write_u32(DP + 4, 0x1000 + 48);

        assert_eq!(bus.read_u64(0), 0xAABB_CCDD_AABB_CCDD);
        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
        assert_eq!(
            (0..3)
                .map(|index| bus.read_u32(DP + index * 4))
                .collect::<Vec<_>>(),
            [0x1000, 0x1030, 0x1030]
        );
    }

    #[test]
    fn runs_commands_on_the_rdp_thread() {
        let mut bus = bus();
        bus.spawn_rdp();
        bus.spawn_rdp();
        load(&mut bus, 0x1000);

        bus.write_u32(DP, 0x8000_1000);
        bus.write_u32(DP + 4, 0x1000 + 48);

        assert_eq!(bus.read_u64(0), 0xAABB_CCDD_AABB_CCDD);
        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
    }

    #[test]
    fn assembles_commands_longer_than_a_word() {
        let mut bus = bus();
        let words = [0x0800_0000_0000_0000, 0, 0, 0, 0x2900_0000_0000_0000];
        for (index, word) in words.into_iter().enumerate() {
            bus.write_u64(0x1000 + index as u32 * 8, word);
        }

        bus.write_u32(DP, 0x1000);
        bus.write_u32(DP + 4, 0x1000 + 40);

        assert_eq!(bus.register(Interface::Mi, 2), mi::DP);
    }

    #[test]
    fn runs_commands_from_dmem_over_the_xbus() {
        let mut bus = bus();
        load(&mut bus, 0x0400_0100);
        bus.write_u32(DP + 12, 2);

        bus.write_u32(DP, 0x100);
        bus.write_u32(DP + 4, 0x100 + 48);

        assert_eq!(bus.read_u32(0), 0xAABB_CCDD);
        assert_eq!(bus.read_u32(DP + 12), XBUS | BUFFER_READY);
    }

    #[test]
    fn reads_nothing_beyond_rdram() {
        let mut bus = bus();

        bus.write_u32(DP, 0x00FF_FFF0);
        bus.write_u32(DP + 4, 0x00FF_FFF8);

        assert_eq!(bus.register(Interface::Mi, 2), 0);
    }

    #[test]
    fn toggles_status_bits_in_pairs() {
        let mut bus = bus();

        bus.write_u32(DP + 12, 0b10_10_10);
        assert_eq!(bus.read_u32(DP + 12), 0b111 | BUFFER_READY);

        bus.write_u32(DP + 12, 0b01_01_11);
        assert_eq!(bus.read_u32(DP + 12), 0b001 | BUFFER_READY);

        bus.write_u32(DP + 16, 1);
        assert_eq!(bus.read_u32(DP + 16), 0);
    }
}
