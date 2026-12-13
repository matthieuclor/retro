mod float;
mod registers;

pub use registers::{CONTROL_OFFSET, Registers, VALUES_OFFSET};

use float::{
    Float, Outcome, UNIMPLEMENTED, add, compare_values, convert, divide, exact, from_integer,
    multiply, square_root, to_integer,
};

use super::{
    Cpu, Exception, Fault, Instruction,
    cop0::{STATUS, STATUS_COP1, STATUS_FULL_FLOAT},
    sign_extend_word,
};
use crate::Bus;

const REVISION: u64 = 0x0A00;
const CONTROL: usize = 31;

impl Cpu {
    pub(super) fn cop1(&mut self, i: Instruction) -> Result<(), Fault> {
        let full = self.cop1_mode()?;
        let (rt, fs) = (i.rt(), i.rd());
        match i.rs() {
            0x00 => {
                let value = self.fpu.read32(fs, full);
                self.write(rt, sign_extend_word(u64::from(value)))
            }
            0x01 => self.write(rt, self.fpu.read64(fs, full)),
            0x02 => {
                let value = match fs {
                    0 => REVISION,
                    CONTROL => sign_extend_word(u64::from(self.fpu.control())),
                    _ => 0,
                };
                self.write(rt, value)
            }
            0x04 => {
                self.fpu.write32(fs, self.gpr[rt] as u32, full);
                Ok(())
            }
            0x05 => {
                self.fpu.write64(fs, self.gpr[rt], full);
                Ok(())
            }
            0x06 => {
                if fs == CONTROL && self.fpu.write_control(self.gpr[rt] as u32) {
                    return Err(Exception::FloatingPoint.into());
                }
                Ok(())
            }
            0x08 => {
                let taken = self.fpu.condition() == (rt & 1 != 0);
                if rt & 2 != 0 {
                    self.branch_likely(taken, i)
                } else {
                    self.branch(taken, i)
                }
            }
            0x10 => self.float_operation::<f32>(i, full),
            0x11 => self.float_operation::<f64>(i, full),
            0x14 | 0x15 => self.integer_operation(i, full),
            _ => Err(Exception::ReservedInstruction.into()),
        }
    }

    pub(super) fn load_float(&mut self, bus: &Bus, i: Instruction, size: u64) -> Result<(), Fault> {
        let full = self.cop1_mode()?;
        let address = self.data_address(i, size, false)?;
        if size == 4 {
            self.fpu.write32(i.rt(), bus.read_u32(address), full);
        } else {
            self.fpu.write64(i.rt(), bus.read_u64(address), full);
        }
        Ok(())
    }

    pub(super) fn store_float(
        &mut self,
        bus: &mut Bus,
        i: Instruction,
        size: u64,
    ) -> Result<(), Fault> {
        let full = self.cop1_mode()?;
        let address = self.data_address(i, size, true)?;
        if size == 4 {
            bus.write_u32(address, self.fpu.read32(i.rt(), full));
        } else {
            bus.write_u64(address, self.fpu.read64(i.rt(), full));
        }
        Ok(())
    }

    pub(crate) fn float_mode(&self) -> Option<bool> {
        self.cop1_mode().ok()
    }

    pub(crate) fn compute_float(&mut self, word: u32) -> bool {
        self.cop1(Instruction(word)).is_err()
    }

    fn cop1_mode(&self) -> Result<bool, Fault> {
        let status = self.cop0.read(STATUS);
        if status & STATUS_COP1 == 0 {
            return Err(Exception::CoprocessorUnusable(1).into());
        }
        Ok(status & STATUS_FULL_FLOAT != 0)
    }

    fn read_float<F: Float>(&self, index: usize, full: bool) -> F {
        F::from_registers(self.fpu.read32(index, full), self.fpu.read64(index, full))
    }

    fn float_operation<F: Float>(&mut self, i: Instruction, full: bool) -> Result<(), Fault> {
        let a: F = self.read_float(i.rd(), full);
        let b: F = self.read_float(i.rt(), full);
        let (mode, flush) = (self.fpu.rounding(), self.fpu.flush());
        let same = !F::SINGLE;
        let (outcome, wide) = match i.funct() {
            0x00 => (add(a, b, mode, flush), same),
            0x01 => (add(a, -b, mode, flush), same),
            0x02 => (multiply(a, b, mode, flush), same),
            0x03 => (divide(a, b, mode, flush), same),
            0x04 => (square_root(a, mode, flush), same),
            0x05 => (exact(a, a.abs(), mode, flush), same),
            0x06 => {
                self.write_float(i.sa() as usize, a.to_register(), same, full);
                return Ok(());
            }
            0x07 => (exact(a, -a, mode, flush), same),
            funct @ 0x08..=0x0F => (to_integer(a, funct & 3, funct < 0x0C), funct < 0x0C),
            0x20 if !F::SINGLE => (convert::<F, f32>(a, mode, flush), false),
            0x21 if F::SINGLE => (convert::<F, f64>(a, mode, flush), true),
            0x24 => (to_integer(a, mode, false), false),
            0x25 => (to_integer(a, mode, true), true),
            funct @ 0x30..=0x3F => return self.compare::<F>(a, b, funct),
            _ => (Err(UNIMPLEMENTED), false),
        };
        self.commit_float(outcome, i.sa() as usize, wide, full)
    }

    fn integer_operation(&mut self, i: Instruction, full: bool) -> Result<(), Fault> {
        let long = i.rs() == 0x15;
        let value = if long {
            self.fpu.read64(i.rd(), full) as i64
        } else {
            i64::from(self.fpu.read32(i.rd(), full) as i32)
        };
        let mode = self.fpu.rounding();
        let (outcome, wide) = match i.funct() {
            0x20 => (from_integer::<f32>(value, long, mode), false),
            0x21 => (from_integer::<f64>(value, long, mode), true),
            _ => (Err(UNIMPLEMENTED), false),
        };
        self.commit_float(outcome, i.sa() as usize, wide, full)
    }

    fn compare<F: Float>(&mut self, a: F, b: F, funct: u32) -> Result<(), Fault> {
        let (result, cause) = if a.is_signaling() || b.is_signaling() {
            (false, UNIMPLEMENTED)
        } else {
            compare_values(a, b, funct & 0xF)
        };
        if self.fpu.commit(cause) {
            return Err(Exception::FloatingPoint.into());
        }
        self.fpu.set_condition(result);
        Ok(())
    }

    fn commit_float(
        &mut self,
        outcome: Outcome,
        target: usize,
        wide: bool,
        full: bool,
    ) -> Result<(), Fault> {
        let (value, cause) = outcome.unwrap_or_else(|cause| (0, cause));
        if self.fpu.commit(cause) {
            return Err(Exception::FloatingPoint.into());
        }
        self.write_float(target, value, wide, full);
        Ok(())
    }

    fn write_float(&mut self, target: usize, value: u64, wide: bool, full: bool) {
        if wide {
            self.fpu.write64(target, value, full);
        } else {
            self.fpu.write32(target, value as u32, full);
        }
    }
}

#[cfg(test)]
mod tests;
