mod cache;
mod cop0;
mod exception;
mod execute;
mod fpu;
mod instruction;
mod tlb;

use std::{mem::offset_of, ops::Range};

pub use exception::Exception;
pub use instruction::Instruction;

use cache::Caches;
use cop0::{
    BAD_VADDR, CAUSE, CAUSE_BRANCH_DELAY, CAUSE_RCP, Cop0, ENTRY_HI, EPC, STATUS, STATUS_BEV,
    STATUS_EXL,
};
use tlb::{Pages, Tlb};

use crate::{Bus, physical_address};

const STACK_POINTER: usize = 29;
const IPL3_ADDRESS: usize = 11;
const TV_TYPE: usize = 20;
const CIC_SEED: usize = 22;
const IPL3_ENTRY: u32 = 0xA400_0040;
const BOOT_STACK: u64 = 0xFFFF_FFFF_A400_1FF0;
const VECTOR_BASE: u64 = 0xFFFF_FFFF_8000_0000;
const BOOTSTRAP_VECTOR_BASE: u64 = 0xFFFF_FFFF_BFC0_0200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fault {
    exception: Exception,
    bad_address: Option<u64>,
}

impl From<Exception> for Fault {
    fn from(exception: Exception) -> Self {
        Self {
            exception,
            bad_address: None,
        }
    }
}

pub(crate) const GPR_OFFSET: u32 = 0;
pub(crate) const HI_OFFSET: u32 = 256;
pub(crate) const LO_OFFSET: u32 = 264;
pub(crate) const PC_OFFSET: u32 = 272;
pub(crate) const NEXT_PC_OFFSET: u32 = 280;
pub(crate) const DELAY_SLOT_OFFSET: u32 = 288;
pub(crate) const STATUS_OFFSET: u32 =
    (offset_of!(Cpu, cop0) + cop0::REGISTERS_OFFSET + 8 * STATUS) as u32;
pub(crate) const FPR_OFFSET: u32 = (offset_of!(Cpu, fpu) + fpu::VALUES_OFFSET) as u32;
pub(crate) const FCSR_OFFSET: u32 = (offset_of!(Cpu, fpu) + fpu::CONTROL_OFFSET) as u32;
pub(crate) const INSTRUCTION_CACHE_OFFSET: u32 =
    (offset_of!(Cpu, caches) + cache::INSTRUCTION_BYTES) as u32;
pub(crate) const DATA_CACHE_OFFSET: u32 = (offset_of!(Cpu, caches) + cache::DATA_BYTES) as u32;
pub(crate) const PAGES_OFFSET: u32 = offset_of!(Cpu, pages) as u32;
pub(crate) use cache::{
    CREATE_DIRTY, DATA_CACHE, DATA_MISS, DIRTY, FILL_OR_WRITEBACK_INVALIDATE, HIT_INVALIDATE,
    HIT_WRITEBACK, INDEX_INVALIDATE, INDEX_STORE_TAG, INSTRUCTION_LINE, INSTRUCTION_MISS,
    UNCACHED_DOUBLEWORD, UNCACHED_SEGMENT, UNCACHED_WORD, UNCACHED_WRITE, VALID, WRITEBACK,
};
pub(crate) use cop0::STATUS as STATUS_REGISTER;
pub(crate) use tlb::{PAGE_FRAME, PAGE_SHIFT, PAGE_SLOTS, PAGE_VALID, PAGE_WRITABLE};
pub(crate) const FLOAT_STATUS: u64 = cop0::STATUS_COP1 | cop0::STATUS_FULL_FLOAT;
pub(crate) const FULL_FLOAT: u64 = cop0::STATUS_FULL_FLOAT;
pub(crate) const FLOAT_USABLE: u64 = cop0::STATUS_COP1;

#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct Cpu {
    gpr: [u64; 32],
    hi: u64,
    lo: u64,
    pc: u64,
    next_pc: u64,
    delay_slot: bool,
    spinning: bool,
    ll_bit: bool,
    cop0: Cop0,
    tlb: Tlb,
    fpu: fpu::Registers,
    caches: Caches,
    pages: Pages,
    mapped_access: bool,
    stall: u64,
}

impl Cpu {
    pub fn boot(entry: u32) -> Self {
        let pc = sign_extend_word(u64::from(entry));
        let mut gpr = [0; 32];
        gpr[STACK_POINTER] = BOOT_STACK;
        Self {
            gpr,
            hi: 0,
            lo: 0,
            pc,
            next_pc: pc.wrapping_add(4),
            delay_slot: false,
            spinning: false,
            ll_bit: false,
            cop0: Cop0::boot(),
            tlb: Tlb::default(),
            fpu: fpu::Registers::default(),
            caches: Caches::default(),
            pages: Pages::default(),
            mapped_access: false,
            stall: 0,
        }
    }

    pub fn resume(entry: u32, count: u32) -> Self {
        let mut cpu = Self::boot(entry);
        cpu.cop0.write(cop0::COUNT, u64::from(count));
        cpu
    }

    pub fn ipl3(tv_type: u32, seed: u8) -> Self {
        let mut cpu = Self::boot(IPL3_ENTRY);
        cpu.gpr[IPL3_ADDRESS] = cpu.pc;
        cpu.gpr[TV_TYPE] = u64::from(tv_type);
        cpu.gpr[CIC_SEED] = u64::from(seed);
        cpu
    }

    pub fn pc(&self) -> u64 {
        self.pc
    }

    pub fn gpr(&self, index: usize) -> u64 {
        self.gpr[index]
    }

    pub fn set_rcp_interrupt(&mut self, pending: bool) {
        let cause = self.cop0.read(CAUSE);
        let cause = if pending {
            cause | CAUSE_RCP
        } else {
            cause & !CAUSE_RCP
        };
        self.cop0.set(CAUSE, cause);
    }

    pub fn step(&mut self, bus: &mut Bus) -> u64 {
        self.stall = 0;
        self.execute_step(bus);
        self.cop0.advance(self.stall);
        self.stall
    }

    fn execute_step(&mut self, bus: &mut Bus) {
        let pc = self.pc;
        let in_delay_slot = self.delay_slot;
        self.delay_slot = false;
        self.spinning = false;
        self.cop0.tick();
        if self.cop0.interrupt_pending() {
            self.raise(Exception::Interrupt.into(), pc, in_delay_slot);
            return;
        }
        let instruction = match self.fetch(bus, pc) {
            Ok(instruction) => instruction,
            Err(fault) => return self.raise(fault, pc, in_delay_slot),
        };
        self.pc = self.next_pc;
        self.next_pc = self.pc.wrapping_add(4);
        let result = self.execute(bus, instruction);
        self.gpr[0] = 0;
        if let Err(fault) = result {
            self.raise(fault, pc, in_delay_slot);
        }
    }

    pub fn spinning(&self) -> bool {
        self.spinning
    }

    pub fn idle(&self, bus: &Bus) -> bool {
        self.spinning
            && !self.cop0.interrupt_pending()
            && self
                .physical(self.pc, 4, false)
                .is_ok_and(|address| bus.read_u32(address) == 0)
    }

    pub fn idle_cycles(&self) -> u64 {
        self.cop0.ticks_to_timer()
    }

    pub fn skip(&mut self, cycles: u64) {
        self.cop0.skip(cycles);
    }

    pub(crate) fn compilable(&self) -> bool {
        !self.delay_slot && !self.cop0.interrupt_pending()
    }

    pub(crate) fn reaches(&self, bus: &Bus, range: &Range<u32>) -> bool {
        let Ok(fetch) = self.physical(self.pc, 4, false) else {
            return false;
        };
        if range.contains(&fetch) {
            return true;
        }
        let i = Instruction(bus.read_u32(fetch));
        let memory = matches!(i.opcode(), 0x1A | 0x1B | 0x20..=0x2E | 0x30..=0x3F);
        let address = self.gpr[i.rs()].wrapping_add(i.signed_immediate());
        memory
            && self
                .physical(address, 1, false)
                .is_ok_and(|address| range.contains(&address))
    }

    pub(crate) fn cycles_to_timer(&self) -> u64 {
        self.cop0.ticks_until_timer()
    }

    pub(crate) fn advance(&mut self, cycles: u64) {
        self.cop0.advance(cycles);
    }

    pub(crate) fn take_mapped_access(&mut self) -> bool {
        std::mem::take(&mut self.mapped_access)
    }

    pub(crate) fn code_address(&self, pc: u64) -> Option<u32> {
        self.physical(pc, 4, false).ok()
    }

    fn fetch(&mut self, bus: &Bus, pc: u64) -> Result<Instruction, Fault> {
        let address = self.physical(pc, 4, false)?;
        self.remember(pc, address, false);
        self.stall += self.caches.fetch(pc, address);
        Ok(Instruction(bus.read_u32(address)))
    }

    fn remember(&mut self, address: u64, physical: u32, store: bool) -> bool {
        let mapped = physical_address(address as u32).is_none();
        if mapped && self.pages.lookup(address as u32, store).is_none() {
            let writable = store || self.tlb.writable(address, self.cop0.read(ENTRY_HI));
            self.pages.fill(address as u32, physical, writable);
        }
        mapped
    }

    fn raise(&mut self, fault: Fault, pc: u64, delay: bool) {
        let Fault {
            exception,
            bad_address,
        } = fault;
        let status = self.cop0.read(STATUS);
        let exception_level = status & STATUS_EXL != 0;
        if let Some(address) = bad_address {
            self.cop0.set(BAD_VADDR, address);
            if exception.translation() {
                self.cop0.record_translation_fault(address);
            }
        }
        let coprocessor = match exception {
            Exception::CoprocessorUnusable(unit) => unit,
            _ => 0,
        };
        self.cop0.record_exception(exception.code(), coprocessor);
        if !exception_level {
            let cause = self.cop0.read(CAUSE) & !CAUSE_BRANCH_DELAY;
            if delay {
                self.cop0.set(EPC, pc.wrapping_sub(4));
                self.cop0.set(CAUSE, cause | CAUSE_BRANCH_DELAY);
            } else {
                self.cop0.set(EPC, pc);
                self.cop0.set(CAUSE, cause);
            }
        }
        self.cop0.set(STATUS, status | STATUS_EXL);
        let base = if status & STATUS_BEV == 0 {
            VECTOR_BASE
        } else {
            BOOTSTRAP_VECTOR_BASE
        };
        self.pc = base + exception.vector_offset(exception_level);
        self.next_pc = self.pc.wrapping_add(4);
        self.delay_slot = false;
    }

    fn physical(&self, address: u64, alignment: u64, store: bool) -> Result<u32, Fault> {
        let fault = |exception| Fault {
            exception,
            bad_address: Some(address),
        };
        if !address.is_multiple_of(alignment) || address != sign_extend_word(address) {
            return Err(fault(Exception::AddressError { store }));
        }
        match physical_address(address as u32) {
            Some(physical) => Ok(physical),
            None => match self.pages.lookup(address as u32, store) {
                Some(physical) => Ok(physical),
                None => self
                    .tlb
                    .translate(address, self.cop0.read(ENTRY_HI), store)
                    .map_err(fault),
            },
        }
    }
}

fn sign_extend_word(value: u64) -> u64 {
    value as u32 as i32 as i64 as u64
}

#[cfg(test)]
pub(crate) mod tests;
