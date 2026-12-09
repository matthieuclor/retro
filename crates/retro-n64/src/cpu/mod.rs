mod cop0;
mod exception;
mod execute;
mod instruction;

pub use exception::Exception;
pub use instruction::Instruction;

use cop0::{
    BAD_VADDR, CAUSE, CAUSE_BRANCH_DELAY, CAUSE_RCP, Cop0, EPC, STATUS, STATUS_BEV, STATUS_EXL,
};

use crate::{Bus, physical_address};

const STACK_POINTER: usize = 29;
const BOOT_STACK: u64 = 0xFFFF_FFFF_A400_1FF0;
const VECTOR_BASE: u64 = 0xFFFF_FFFF_8000_0000;
const BOOTSTRAP_VECTOR_BASE: u64 = 0xFFFF_FFFF_BFC0_0200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Processor {
    Cpu,
    Rsp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unimplemented {
    pub processor: Processor,
    pub pc: u64,
    pub instruction: Instruction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Exception(Exception, Option<u64>),
    Unimplemented,
}

impl From<Exception> for Fault {
    fn from(exception: Exception) -> Self {
        Self::Exception(exception, None)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    gpr: [u64; 32],
    hi: u64,
    lo: u64,
    pc: u64,
    next_pc: u64,
    delay_slot: bool,
    ll_bit: bool,
    cop0: Cop0,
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
            ll_bit: false,
            cop0: Cop0::boot(),
        }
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

    pub fn step(&mut self, bus: &mut Bus) -> Result<(), Unimplemented> {
        let pc = self.pc;
        let in_delay_slot = self.delay_slot;
        self.delay_slot = false;
        self.cop0.tick();
        if self.cop0.interrupt_pending() {
            self.raise(Exception::Interrupt, None, pc, in_delay_slot);
            return Ok(());
        }
        let instruction = match self.fetch(bus, pc) {
            Ok(instruction) => instruction,
            Err(fault) => return self.handle(fault, pc, in_delay_slot, Instruction(0)),
        };
        self.pc = self.next_pc;
        self.next_pc = self.pc.wrapping_add(4);
        let result = self.execute(bus, instruction);
        self.gpr[0] = 0;
        match result {
            Ok(()) => Ok(()),
            Err(fault) => self.handle(fault, pc, in_delay_slot, instruction),
        }
    }

    fn fetch(&self, bus: &Bus, pc: u64) -> Result<Instruction, Fault> {
        let address = self.physical(pc, 4, false)?;
        Ok(Instruction(bus.read_u32(address)))
    }

    fn handle(
        &mut self,
        fault: Fault,
        pc: u64,
        in_delay_slot: bool,
        instruction: Instruction,
    ) -> Result<(), Unimplemented> {
        match fault {
            Fault::Exception(exception, bad_address) => {
                self.raise(exception, bad_address, pc, in_delay_slot);
                Ok(())
            }
            Fault::Unimplemented => {
                self.pc = pc;
                self.next_pc = pc.wrapping_add(4);
                self.delay_slot = in_delay_slot;
                Err(Unimplemented {
                    processor: Processor::Cpu,
                    pc,
                    instruction,
                })
            }
        }
    }

    fn raise(&mut self, exception: Exception, bad_address: Option<u64>, pc: u64, delay: bool) {
        let status = self.cop0.read(STATUS);
        let exception_level = status & STATUS_EXL != 0;
        if let Some(address) = bad_address {
            self.cop0.set(BAD_VADDR, address);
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
        if !address.is_multiple_of(alignment) || address != sign_extend_word(address) {
            return Err(Fault::Exception(
                Exception::AddressError { store },
                Some(address),
            ));
        }
        physical_address(address as u32).ok_or(Fault::Exception(
            Exception::TlbMiss { store },
            Some(address),
        ))
    }
}

fn sign_extend_word(value: u64) -> u64 {
    value as u32 as i32 as i64 as u64
}

#[cfg(test)]
pub(crate) mod tests;
