use super::{Bus, mi, pif::RAM_SIZE};

const DRAM_ADDR: usize = 0;
const PIF_READ: usize = 1;
const PIF_WRITE: usize = 4;
const STATUS: usize = 6;

const DRAM_MASK: u32 = 0x00FF_FFFF;
const STATUS_DMA_BUSY: u32 = 1;
const STATUS_INTERRUPT: u32 = 1 << 12;
const WRITE_CYCLES: u64 = 4065 * 3 / 2;
pub(super) const DIRECT_WRITE_CYCLES: u64 = 2150 * 3 / 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Si {
    registers: [u32; 16],
    interrupt: bool,
    remaining: u64,
}

impl Bus {
    pub(super) fn read_si(&self, index: usize) -> u32 {
        match index {
            STATUS => {
                let interrupt = if self.si.interrupt {
                    STATUS_INTERRUPT
                } else {
                    0
                };
                let busy = if self.si.remaining > 0 {
                    STATUS_DMA_BUSY
                } else {
                    0
                };
                interrupt | busy
            }
            _ => self.si.registers[index],
        }
    }

    pub(super) fn write_si(&mut self, index: usize, value: u32) {
        match index {
            DRAM_ADDR => self.si.registers[DRAM_ADDR] = value & DRAM_MASK,
            PIF_READ => {
                let cycles = self.pif.joybus_cycles();
                self.pif.execute(self.save.as_mut());
                let dram = self.si.registers[DRAM_ADDR] as usize;
                for (offset, byte) in self.pif.ram.iter().enumerate() {
                    self.rdram.store(dram + offset, [*byte]);
                }
                self.touch(dram, RAM_SIZE);
                self.si_start(cycles);
            }
            PIF_WRITE => {
                let dram = self.si.registers[DRAM_ADDR] as usize;
                for (offset, byte) in self.pif.ram.iter_mut().enumerate() {
                    *byte = self.rdram.load(dram + offset).map_or(0, |[byte]| byte);
                }
                self.pif.written(0, RAM_SIZE);
                self.si_start(WRITE_CYCLES);
            }
            STATUS => {
                self.si.interrupt = false;
                self.mi.clear(mi::SI);
            }
            _ => self.si.registers[index] = value,
        }
    }

    pub(super) fn si_start(&mut self, cycles: u64) {
        self.sync();
        self.si.remaining = cycles;
        self.next_event = self.next_event.min(cycles);
    }

    pub(super) fn si_tick(&mut self, cycles: u64) {
        if self.si.remaining == 0 {
            return;
        }
        self.si.remaining = self.si.remaining.saturating_sub(cycles);
        if self.si.remaining == 0 {
            self.si.interrupt = true;
            self.mi.raise(mi::SI);
        }
    }

    pub(super) fn si_cycles_to_completion(&self) -> u64 {
        match self.si.remaining {
            0 => u64::MAX,
            remaining => remaining,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DIRECT_WRITE_CYCLES;
    use crate::{
        Controller, RamSize,
        bus::{Bus, Interface, tests::test_rom},
    };

    const SI: u32 = 0x0480_0000;
    const PIF_RAM: u32 = 0x1FC0_07C0;

    fn bus() -> Bus {
        Bus::new(&test_rom(), RamSize::Base)
    }

    fn frame(bus: &mut Bus, address: u32) {
        for (index, word) in [0xFF01_0401_u32, 0, 0xFE00_0000].into_iter().enumerate() {
            bus.write_u32(address + index as u32 * 4, word);
        }
        bus.write_u32(address + 0x3C, 1);
    }

    #[test]
    fn configures_the_pif_then_reads_the_controller_back() {
        let mut bus = bus();
        frame(&mut bus, 0x1000);
        bus.set_controller(
            0,
            Some(Controller {
                buttons: Controller::START,
                x: 1,
                y: 2,
            }),
        );

        bus.write_u32(SI, 0x1000);
        bus.write_u32(SI + 0x10, PIF_RAM);
        assert_eq!(bus.read_u32(PIF_RAM + 0x3C), 0);

        bus.write_u32(SI, 0xFF00_2000);
        bus.write_u32(SI + 0x04, PIF_RAM);

        assert_eq!(bus.read_u32(SI), 0x2000);
        assert_eq!(bus.read_u32(PIF_RAM + 4), 0x1000_0102);
        assert_eq!(bus.read_u32(0x2004), 0x1000_0102);
        assert_eq!(bus.read_u32(0x2008), 0xFE00_0000);
    }

    #[test]
    fn signals_each_transfer_until_the_status_is_written() {
        let mut bus = bus();

        bus.write_u32(SI + 0x04, PIF_RAM);

        assert_eq!(bus.read_u32(SI + 0x18), 1);
        bus.tick(31_049);
        assert_eq!(bus.register(Interface::Mi, 2), 0);

        bus.tick(1);

        assert_eq!(bus.read_u32(SI + 0x18), 1 << 12);
        assert_eq!(bus.register(Interface::Mi, 2), 1 << 1);

        bus.write_u32(SI + 0x18, 0);

        assert_eq!(bus.read_u32(SI + 0x18), 0);
        assert_eq!(bus.register(Interface::Mi, 2), 0);
    }

    #[test]
    fn signals_direct_writes_to_pif_ram() {
        let mut bus = bus();

        bus.write_u32(PIF_RAM + 0x3C, 0x08);
        bus.tick(DIRECT_WRITE_CYCLES);

        assert_eq!(bus.read_u32(PIF_RAM + 0x3C), 0);
        assert_eq!(bus.read_u32(SI + 0x18), 1 << 12);
    }

    #[test]
    fn clips_transfers_at_the_end_of_rdram() {
        let mut bus = bus();
        bus.write_u32(PIF_RAM, 0x1122_3344);
        bus.write_u32(PIF_RAM + 0x3C, 0x5566_7700);

        bus.write_u32(SI, 0x003F_FFE0);
        bus.write_u32(SI + 0x04, PIF_RAM);
        assert_eq!(bus.read_u32(0x003F_FFE0), 0x1122_3344);

        bus.write_u32(SI + 0x10, PIF_RAM);
        assert_eq!(bus.read_u32(PIF_RAM), 0x1122_3344);
        assert_eq!(bus.read_u32(PIF_RAM + 0x3C), 0);
    }

    #[test]
    fn keeps_the_other_registers() {
        let mut bus = bus();

        bus.write_u32(SI + 0x08, 0x1234_5678);
        bus.write_u32(SI + 0x14, 0x9ABC_DEF0);

        assert_eq!(bus.read_u32(SI + 0x08), 0x1234_5678);
        assert_eq!(bus.read_u32(SI + 0x14), 0x9ABC_DEF0);
    }
}
