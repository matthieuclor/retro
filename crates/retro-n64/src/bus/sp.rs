use std::cell::Cell;

use super::{Bus, mi};
use crate::dmem::Dmem;

const MEM_ADDR: usize = 0;
const DRAM_ADDR: usize = 1;
const RD_LEN: usize = 2;
const WR_LEN: usize = 3;
const STATUS: usize = 4;
const DMA_FULL_REGISTER: usize = 5;
const DMA_BUSY_REGISTER: usize = 6;
const SEMAPHORE: usize = 7;
const PC: usize = 8;

const MEM_MASK: u32 = 0x1FF8;
const BANK: u32 = 0x1000;
const OFFSET_MASK: u32 = 0xFFF;
const DRAM_MASK: u32 = 0x00FF_FFF8;
const LENGTH_READBACK: u32 = 0xFF8;
const PC_MASK: u32 = 0xFFC;
const GRANULE_SHIFT: usize = 6;

pub const HALTED: u32 = 1;
pub const BROKE: u32 = 1 << 1;
const DMA_BUSY: u32 = 1 << 2;
const DMA_FULL: u32 = 1 << 3;
const SSTEP: u32 = 1 << 5;
const DMA_BYTES_PER_TEN_CYCLES: u64 = 37;
const INTBREAK: u32 = 1 << 6;
const SIGNALS: u32 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sp {
    mem_addr: u32,
    dram_addr: u32,
    pending_mem_addr: u32,
    pending_dram_addr: u32,
    skip: u32,
    status: u32,
    semaphore: Cell<bool>,
    pc: u32,
    next_pc: u32,
    queued_until: u64,
    busy_until: u64,
}

impl Default for Sp {
    fn default() -> Self {
        Self {
            mem_addr: 0,
            dram_addr: 0,
            pending_mem_addr: 0,
            pending_dram_addr: 0,
            skip: 0,
            status: HALTED,
            semaphore: Cell::new(false),
            pc: 0,
            next_pc: 4,
            queued_until: 0,
            busy_until: 0,
        }
    }
}

impl Bus {
    pub(super) fn read_sp(&self, index: usize) -> u32 {
        match index {
            MEM_ADDR => self.sp.mem_addr,
            DRAM_ADDR => self.sp.dram_addr,
            RD_LEN | WR_LEN => (self.sp.skip << 20) | LENGTH_READBACK,
            STATUS => self.sp.status | self.dma_status(),
            DMA_FULL_REGISTER => u32::from(self.dma_status() & DMA_FULL != 0),
            DMA_BUSY_REGISTER => u32::from(self.dma_status() & DMA_BUSY != 0),
            SEMAPHORE => u32::from(self.sp.semaphore.replace(true)),
            PC => self.sp.pc,
            _ => 0,
        }
    }

    pub(super) fn write_sp(&mut self, index: usize, value: u32) {
        match index {
            MEM_ADDR => self.sp.pending_mem_addr = value & MEM_MASK,
            DRAM_ADDR => self.sp.pending_dram_addr = value & DRAM_MASK,
            RD_LEN => self.sp_dma(value, true),
            WR_LEN => self.sp_dma(value, false),
            STATUS => self.write_sp_status(value),
            SEMAPHORE => self.sp.semaphore.set(value & 1 != 0),
            PC => self.set_rsp_pc(value & PC_MASK),
            _ => {}
        }
    }

    fn dma_status(&self) -> u32 {
        let now = self.now();
        let full = if now < self.sp.queued_until {
            DMA_FULL
        } else {
            0
        };
        let busy = if now < self.sp.busy_until {
            DMA_BUSY
        } else {
            0
        };
        full | busy
    }

    fn occupy_dma(&mut self, bytes: u64) {
        let now = self.now();
        let start = self.sp.busy_until.max(now);
        self.sp.queued_until = start;
        self.sp.busy_until = start + (bytes * 10).div_ceil(DMA_BYTES_PER_TEN_CYCLES);
    }

    pub(crate) fn dma_horizon(&self) -> u64 {
        match self.sp.busy_until.saturating_sub(self.now()) {
            0 => u64::MAX,
            remaining => remaining.next_multiple_of(2),
        }
    }

    pub(crate) fn rsp_halted(&self) -> bool {
        self.sp.status & HALTED != 0
    }

    pub(crate) fn rsp_pc(&self) -> (u32, u32) {
        (self.sp.pc, self.sp.next_pc)
    }

    pub(crate) fn set_rsp_pc(&mut self, pc: u32) {
        self.sp.pc = pc;
        self.sp.next_pc = (pc + 4) & PC_MASK;
    }

    pub(crate) fn set_rsp_pcs(&mut self, pc: u32, next_pc: u32) {
        self.sp.pc = pc;
        self.sp.next_pc = next_pc;
    }

    pub(crate) fn rsp_break(&mut self) {
        self.sp.status |= BROKE | HALTED;
        if self.sp.status & INTBREAK != 0 {
            self.mi.raise(mi::SP);
        }
    }

    pub(crate) fn imem(&self) -> &[u8] {
        &self.imem[..]
    }

    pub(crate) fn imem_word(&self, pc: u32) -> u32 {
        let offset = (pc & PC_MASK) as usize;
        u32::from_be_bytes([
            self.imem[offset],
            self.imem[offset + 1],
            self.imem[offset + 2],
            self.imem[offset + 3],
        ])
    }

    pub(crate) fn take_imem_written(&mut self) -> u64 {
        std::mem::take(&mut self.imem_written)
    }

    #[cfg(test)]
    pub(crate) fn dmem(&self) -> &Dmem {
        &self.dmem
    }

    pub(crate) fn dmem_mut(&mut self) -> &mut Dmem {
        &mut self.dmem
    }

    fn write_sp_status(&mut self, value: u32) {
        let bit = |position: u32| value & (1 << position) != 0;
        let mut status = self.sp.status;
        status = toggle(status, HALTED, bit(0), bit(1));
        if bit(2) {
            status &= !BROKE;
        }
        if bit(3) {
            self.mi.clear(mi::SP);
        }
        if bit(4) {
            self.mi.raise(mi::SP);
        }
        status = toggle(status, SSTEP, bit(5), bit(6));
        status = toggle(status, INTBREAK, bit(7), bit(8));
        for signal in 0..SIGNALS {
            status = toggle(
                status,
                1 << (7 + signal),
                bit(9 + signal * 2),
                bit(10 + signal * 2),
            );
        }
        self.sp.status = status;
    }

    fn sp_dma(&mut self, value: u32, to_sp: bool) {
        let length = (value & 0xFF8) + 8;
        let rows = ((value >> 12) & 0xFF) + 1;
        let skip = value >> 20;
        let bank = self.sp.pending_mem_addr & BANK;
        let mut memory = self.sp.pending_mem_addr & OFFSET_MASK;
        let mut dram = self.sp.pending_dram_addr;
        self.occupy_dma(u64::from(length * rows));
        for _ in 0..rows {
            let mut offset = 0;
            while offset < length {
                let local = ((memory + offset) & OFFSET_MASK) as usize;
                let count = ((length - offset) as usize).min(OFFSET_MASK as usize + 1 - local);
                let ram = (dram + offset) as usize..(dram + offset) as usize + count;
                let sp_memory = if bank == 0 {
                    &mut *self.dmem
                } else {
                    &mut self.imem
                };
                let local = &mut sp_memory[local..local + count];
                if to_sp {
                    match self.rdram.view(ram.clone()) {
                        Some(source) => local.copy_from_slice(source),
                        None => {
                            for (index, byte) in local.iter_mut().enumerate() {
                                *byte = self.rdram.load(ram.start + index).map_or(0, |[byte]| byte);
                            }
                        }
                    }
                } else if let Some(target) = self.rdram.view_mut(ram.clone()) {
                    target.copy_from_slice(local);
                } else {
                    for (index, &byte) in local.iter().enumerate() {
                        self.rdram.store(ram.start + index, [byte]);
                    }
                }
                offset += count as u32;
            }
            if !to_sp {
                self.touch(dram as usize, length as usize);
            } else if bank != 0 {
                self.imem_written |= granules(memory as usize, length as usize);
            }
            memory = (memory + length) & OFFSET_MASK;
            dram = (dram + length + skip) & DRAM_MASK;
        }
        self.sp.mem_addr = bank | memory;
        self.sp.dram_addr = dram.wrapping_sub(skip) & DRAM_MASK;
        self.sp.skip = skip;
    }
}

pub(super) fn granules(offset: usize, length: usize) -> u64 {
    let first = offset >> GRANULE_SHIFT;
    let last = (offset + length - 1) >> GRANULE_SHIFT;
    (first..=last).fold(0, |mask, granule| mask | 1 << (granule % 64))
}

fn toggle(state: u32, bit: u32, clear: bool, set: bool) -> u32 {
    match (clear, set) {
        (true, false) => state & !bit,
        (false, true) => state | bit,
        _ => state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RamSize,
        bus::{Interface, tests::test_rom},
    };

    const SP: u32 = 0x0404_0000;

    fn bus() -> Bus {
        Bus::new(&test_rom(), RamSize::Base)
    }

    #[test]
    fn starts_halted() {
        let bus = bus();

        assert!(bus.rsp_halted());
        assert_eq!(bus.read_u32(SP + 0x10), HALTED);
    }

    #[test]
    fn copies_rdram_into_dmem_and_back() {
        let mut bus = bus();
        for offset in (0..16).step_by(4) {
            bus.write_u32(0x2000 + offset, 0x1111_1111 * (offset + 1));
        }

        bus.write_u32(SP, 0x0000_0010);
        bus.write_u32(SP + 4, 0x0000_2000);
        bus.write_u32(SP + 8, 0x0000_000F);

        assert_eq!(bus.read_u32(0x0400_0010), 0x1111_1111);
        assert_eq!(bus.read_u32(0x0400_001C), 0x1111_1111 * 13);
        assert_eq!(bus.read_u32(SP), 0x20);
        assert_eq!(bus.read_u32(SP + 4), 0x2010);
        assert_eq!(bus.read_u32(SP + 8), 0xFF8);

        bus.write_u32(SP, 0x0000_0010);
        bus.write_u32(SP + 4, 0x0000_3000);
        bus.write_u32(SP + 0x0C, 0x0000_0007);

        assert_eq!(bus.read_u32(0x3000), 0x1111_1111);
        assert_eq!(bus.read_u32(0x3008), 0);
    }

    #[test]
    fn stays_busy_for_the_length_of_a_transfer_and_queues_the_next() {
        let mut bus = bus();

        bus.write_u32(SP + 8, 0x0000_0FF8);
        bus.write_u32(SP + 8, 0x0000_0007);

        assert_eq!(bus.read_u32(SP + 0x10), HALTED | DMA_BUSY | DMA_FULL);
        assert_eq!((bus.read_u32(SP + 0x14), bus.read_u32(SP + 0x18)), (1, 1));

        bus.tick(1108);

        assert_eq!(bus.read_u32(SP + 0x10), HALTED | DMA_BUSY);
        assert_eq!((bus.read_u32(SP + 0x14), bus.read_u32(SP + 0x18)), (0, 1));

        assert_eq!(bus.dma_horizon(), 4);

        bus.tick(3);

        assert_eq!(bus.read_u32(SP + 0x10), HALTED);
        assert_eq!(bus.dma_horizon(), u64::MAX);
        assert_eq!((bus.read_u32(SP + 0x14), bus.read_u32(SP + 0x18)), (0, 0));
    }

    #[test]
    fn shows_written_addresses_only_once_a_transfer_starts() {
        let mut bus = bus();
        bus.write_u32(SP, 0x20);
        bus.write_u32(SP + 4, 0x400);

        assert_eq!((bus.read_u32(SP), bus.read_u32(SP + 4)), (0, 0));

        bus.write_u32(SP + 8, 7);

        assert_eq!((bus.read_u32(SP), bus.read_u32(SP + 4)), (0x28, 0x408));

        bus.write_u32(SP + 8, 7);

        assert_eq!((bus.read_u32(SP), bus.read_u32(SP + 4)), (0x28, 0x408));
    }

    #[test]
    fn transfers_rows_with_a_skip_into_imem() {
        let mut bus = bus();
        bus.write_u32(0x2000, 0xAAAA_AAAA);
        bus.write_u32(0x2010, 0xBBBB_BBBB);

        bus.write_u32(SP, 0x0000_1FF8);
        bus.write_u32(SP + 4, 0x0000_2000);
        bus.write_u32(SP + 8, 0x0080_1007);

        assert_eq!(bus.read_u32(0x0400_1FF8), 0xAAAA_AAAA);
        assert_eq!(bus.read_u32(0x0400_1000), 0xBBBB_BBBB);
        assert_eq!(bus.read_u32(SP), 0x1008);
        assert_eq!(bus.read_u32(SP + 4), 0x2018);
        assert_eq!(bus.read_u32(SP + 8), 0x0080_0FF8);
        assert_eq!(bus.take_imem_written(), 1 << 63 | 1);
        assert_eq!(bus.take_imem_written(), 0);
    }

    #[test]
    fn ignores_rdram_outside_the_installed_memory() {
        let mut bus = bus();
        bus.write_u32(0x0400_0000, 0x1234_5678);

        bus.write_u32(SP + 4, 0x0040_0000);
        bus.write_u32(SP + 0x0C, 7);
        bus.write_u32(SP, 0);
        bus.write_u32(SP + 4, 0x0040_0000);
        bus.write_u32(SP + 8, 7);

        assert_eq!(bus.read_u32(0x0400_0000), 0);
    }

    #[test]
    fn copies_the_installed_part_of_a_transfer_crossing_the_end_of_rdram() {
        let mut bus = bus();
        bus.write_u32(0x003F_FFFC, 0x1234_5678);
        bus.write_u32(0x0400_0000, 0xAAAA_AAAA);
        bus.write_u32(0x0400_0004, 0xBBBB_BBBB);

        bus.write_u32(SP, 0);
        bus.write_u32(SP + 4, 0x003F_FFF8);
        bus.write_u32(SP + 0x0C, 15);
        assert_eq!(bus.read_u32(0x003F_FFFC), 0xBBBB_BBBB);

        bus.write_u32(0x003F_FFFC, 0x1234_5678);
        bus.write_u32(SP, 0);
        bus.write_u32(SP + 4, 0x003F_FFF8);
        bus.write_u32(SP + 8, 15);

        assert_eq!(bus.read_u32(0x0400_0004), 0x1234_5678);
        assert_eq!(bus.read_u32(0x0400_0008), 0);
    }

    #[test]
    fn writes_every_status_bit() {
        let mut bus = bus();

        bus.write_u32(SP + 0x10, 1 | (1 << 6) | (1 << 8) | (1 << 10) | (1 << 24));
        assert_eq!(
            bus.read_u32(SP + 0x10),
            SSTEP | INTBREAK | (1 << 7) | (1 << 14)
        );
        assert!(!bus.rsp_halted());

        bus.write_u32(SP + 0x10, 2 | (1 << 5) | (1 << 7) | (1 << 9) | (1 << 23));
        assert_eq!(bus.read_u32(SP + 0x10), HALTED);

        bus.write_u32(SP + 0x10, 3);
        assert_eq!(bus.read_u32(SP + 0x10), HALTED);
    }

    #[test]
    fn raises_and_acknowledges_the_sp_interrupt() {
        let mut bus = bus();

        bus.write_u32(SP + 0x10, 1 << 4);
        assert_eq!(bus.register(Interface::Mi, 2), mi::SP);

        bus.write_u32(SP + 0x10, 1 << 3);
        assert_eq!(bus.register(Interface::Mi, 2), 0);
    }

    #[test]
    fn breaks_and_interrupts_when_asked() {
        let mut bus = bus();
        bus.write_u32(SP + 0x10, 1);

        bus.rsp_break();
        assert_eq!(bus.read_u32(SP + 0x10), HALTED | BROKE);
        assert_eq!(bus.register(Interface::Mi, 2), 0);

        bus.write_u32(SP + 0x10, 1 | (1 << 2) | (1 << 8));
        assert_eq!(bus.read_u32(SP + 0x10), INTBREAK);
        bus.rsp_break();
        assert_eq!(bus.register(Interface::Mi, 2), mi::SP);
    }

    #[test]
    fn takes_the_semaphore_on_read() {
        let mut bus = bus();

        assert_eq!(bus.read_u32(SP + 0x1C), 0);
        assert_eq!(bus.read_u32(SP + 0x1C), 1);
        bus.write_u32(SP + 0x1C, 0);
        assert_eq!(bus.read_u32(SP + 0x1C), 0);
        assert_eq!(bus.read_u32(SP + 0x14), 0);
        assert_eq!(bus.read_u32(SP + 0x18), 0);
    }

    #[test]
    fn sets_the_program_counter() {
        let mut bus = bus();

        bus.write_u32(0x0408_0000, 0xFFFF_FFFF);
        assert_eq!(bus.read_u32(0x0408_0000), 0xFFC);
        assert_eq!(bus.rsp_pc(), (0xFFC, 0));

        bus.set_rsp_pcs(0, 0x120);
        assert_eq!(bus.rsp_pc(), (0, 0x120));
        bus.write_u32(0x0408_0004, 1);
        assert_eq!(bus.read_u32(0x0408_0004), 0);
    }

    #[test]
    fn reads_imem_words_and_wraps_dmem_bytes() {
        let mut bus = bus();
        bus.write_u32(0x0400_1084, 0x0102_0304);
        bus.dmem_mut().set_byte(0x1003, 0xAB);

        assert_eq!(bus.imem_word(0x1084), 0x0102_0304);
        assert_eq!(bus.take_imem_written(), 1 << 2);
        assert_eq!(bus.dmem().byte(0x0003), 0xAB);
    }
}
